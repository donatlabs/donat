//! The bounded queue calls wait in between the request that made them and
//! the statement that writes them, and how one flush is cut into statements.
//!
//! A row is queued already encoded — the JSON object the insert statement
//! reads with `jsonb_to_recordset` — so what the budgets measure is exactly
//! what goes on the wire: a statement's payload is the rows joined by `,`
//! between `[` and `]`.
//!
//! The queue is bounded twice. Rows bound the bookkeeping per call; bytes
//! bound memory, which rows alone cannot see. Over either budget the oldest
//! rows go first, and the newest is kept whatever it costs: the budget is a
//! guardrail for the engine's memory, not a filter on what is journalled.
//! What was dropped is counted and said in the log at the next flush.

// Contains translated third-party code; see THIRD_PARTY_NOTICES.md.

use std::collections::VecDeque;
use std::ops::Range;

/// What a statement's payload costs besides its rows: `[` and `]`.
const STATEMENT_FRAMING_BYTES: usize = "[]".len();
/// What each row after the first costs besides itself: `,`.
const ROW_SEPARATOR_BYTES: usize = ",".len();

/// How much the queue may hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct QueueBudget {
    pub(crate) max_rows: usize,
    pub(crate) max_bytes: usize,
}

/// Calls waiting to be written, oldest first.
#[derive(Debug)]
pub(crate) struct CallQueue {
    rows: VecDeque<String>,
    bytes: usize,
    dropped: u64,
    budget: QueueBudget,
}

impl CallQueue {
    pub(crate) fn new(budget: QueueBudget) -> Self {
        Self {
            rows: VecDeque::new(),
            bytes: 0,
            dropped: 0,
            budget,
        }
    }

    /// How many calls wait.
    pub(crate) fn len(&self) -> usize {
        self.rows.len()
    }

    /// Queue one encoded call, newest last, and drop the oldest until the
    /// queue is within its budget again.
    pub(crate) fn push(&mut self, row: String) {
        self.bytes += row.len();
        self.rows.push_back(row);
        self.trim();
    }

    /// Put rows a flush could not write back in front of what arrived since,
    /// in their order, and drop the oldest until the queue is within its
    /// budget again — which drops the rows put back first.
    pub(crate) fn put_back(&mut self, rows: Vec<String>) {
        for row in rows.into_iter().rev() {
            self.bytes += row.len();
            self.rows.push_front(row);
        }
        self.trim();
    }

    /// Everything that waits, oldest first, leaving the queue empty.
    pub(crate) fn take_all(&mut self) -> Vec<String> {
        self.bytes = 0;
        self.rows.drain(..).collect()
    }

    /// How many calls were dropped since this was last asked.
    pub(crate) fn take_dropped(&mut self) -> u64 {
        std::mem::take(&mut self.dropped)
    }

    /// Drop the oldest rows until both budgets hold, keeping the newest
    /// whatever it costs.
    fn trim(&mut self) {
        while self.rows.len() > 1
            && (self.rows.len() > self.budget.max_rows || self.bytes > self.budget.max_bytes)
        {
            let dropped = self.rows.pop_front().expect("more than one row");
            self.bytes -= dropped.len();
            self.dropped += 1;
        }
    }
}

/// Consecutive ranges of `rows` that each fit in one statement of at most
/// `max_rows` rows and `max_bytes` bytes of payload, framing and separators
/// counted. Together they cover every row once, in order. A row larger than
/// `max_bytes` on its own is a range of its own rather than dropped.
pub(crate) fn write_batches(
    rows: &[String],
    max_bytes: usize,
    max_rows: usize,
) -> Vec<Range<usize>> {
    let mut batches = Vec::new();
    let mut start = 0;
    while start < rows.len() {
        let mut end = start + 1;
        let mut used = STATEMENT_FRAMING_BYTES + rows[start].len();
        while end < rows.len()
            && end - start < max_rows
            && used + ROW_SEPARATOR_BYTES + rows[end].len() <= max_bytes
        {
            used += ROW_SEPARATOR_BYTES + rows[end].len();
            end += 1;
        }
        batches.push(start..end);
        start = end;
    }
    batches
}

/// The payload of one statement: the rows of `batch` as one JSON array.
pub(crate) fn payload(rows: &[String]) -> String {
    let mut payload = String::with_capacity(
        STATEMENT_FRAMING_BYTES
            + rows
                .iter()
                .map(|row| row.len() + ROW_SEPARATOR_BYTES)
                .sum::<usize>(),
    );
    payload.push('[');
    for (index, row) in rows.iter().enumerate() {
        if index > 0 {
            payload.push(',');
        }
        payload.push_str(row);
    }
    payload.push(']');
    payload
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(n: usize, bytes: usize) -> String {
        let prefix = format!("{{\"n\":{n},\"pad\":\"");
        let pad = bytes.saturating_sub(prefix.len() + 2);
        format!("{prefix}{}\"}}", "x".repeat(pad))
    }

    fn numbers(queue: &mut CallQueue) -> Vec<usize> {
        queue
            .take_all()
            .iter()
            .map(|row| {
                let value: serde_json::Value = serde_json::from_str(row).unwrap();
                value["n"].as_u64().unwrap() as usize
            })
            .collect()
    }

    #[test]
    fn the_oldest_rows_go_first_over_the_row_budget() {
        let mut queue = CallQueue::new(QueueBudget {
            max_rows: 2,
            max_bytes: usize::MAX,
        });
        for n in 1..=5 {
            queue.push(row(n, 20));
        }
        assert_eq!(queue.take_dropped(), 3);
        assert_eq!(queue.take_dropped(), 0, "the count is reported once");
        assert_eq!(numbers(&mut queue), [4, 5]);
    }

    #[test]
    fn the_oldest_rows_go_first_over_the_byte_budget() {
        let mut queue = CallQueue::new(QueueBudget {
            max_rows: usize::MAX,
            max_bytes: 100,
        });
        for n in 1..=4 {
            queue.push(row(n, 40));
        }
        // 4 x 40 bytes over a 100-byte budget: two fit.
        assert_eq!(queue.take_dropped(), 2);
        assert_eq!(numbers(&mut queue), [3, 4]);
    }

    #[test]
    fn the_newest_row_is_kept_whatever_it_costs() {
        let mut queue = CallQueue::new(QueueBudget {
            max_rows: 10,
            max_bytes: 50,
        });
        queue.push(row(1, 20));
        queue.push(row(2, 500));
        assert_eq!(queue.take_dropped(), 1);
        assert_eq!(numbers(&mut queue), [2]);
    }

    #[test]
    fn rows_put_back_are_older_than_what_arrived_since_and_go_first() {
        let mut queue = CallQueue::new(QueueBudget {
            max_rows: 3,
            max_bytes: usize::MAX,
        });
        queue.push(row(1, 20));
        queue.push(row(2, 20));
        let unwritten = queue.take_all();
        queue.push(row(3, 20));
        queue.push(row(4, 20));
        queue.put_back(unwritten);
        assert_eq!(queue.take_dropped(), 1);
        assert_eq!(numbers(&mut queue), [2, 3, 4]);
    }

    #[test]
    fn batches_cover_every_row_once_within_both_budgets() {
        let rows: Vec<String> = (1..=7).map(|n| row(n, 20)).collect();
        assert!(rows.iter().all(|row| row.len() == 20));
        // Five rows by count.
        assert_eq!(write_batches(&rows, usize::MAX, 5), vec![0..5, 5..7]);
        // By bytes: [ + 20 + , + 20 + , + 20 + ] is 64; a fourth would be 85.
        assert_eq!(write_batches(&rows, 64, 100), vec![0..3, 3..6, 6..7]);
        assert_eq!(write_batches(&rows, 63, 100), vec![0..2, 2..4, 4..6, 6..7]);
        assert!(write_batches(&[], 100, 100).is_empty());
    }

    #[test]
    fn a_row_over_the_byte_budget_is_written_alone() {
        let rows = vec![row(1, 20), row(2, 500), row(3, 20)];
        assert_eq!(write_batches(&rows, 100, 100), vec![0..1, 1..2, 2..3]);
    }

    #[test]
    fn the_byte_budget_measures_the_payload_exactly() {
        let rows: Vec<String> = (1..=3).map(|n| row(n, 20)).collect();
        let batch = write_batches(&rows, 64, 100)[0].clone();
        assert_eq!(batch, 0..3);
        assert_eq!(payload(&rows[batch]).len(), 64);
        let parsed: serde_json::Value = serde_json::from_str(&payload(&rows)).unwrap();
        assert_eq!(parsed.as_array().map(Vec::len), Some(3));
    }
}
