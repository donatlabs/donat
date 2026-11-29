//! Finding what a question is about, by the words it shares with a text.
//!
//! No model and no index: a question and a text are each reduced to a set of
//! words, and a text scores one for every word of the question it has. A text
//! that contains the whole question as written scores five more. What scores
//! nothing is not an answer, and equal scores are ordered by a key the caller
//! names, so the same question gets the same answer for the life of the
//! process.
//!
//! It finds words, not meanings: a question phrased with none of the words a
//! worked example uses does not find it.
// Contains translated third-party code; see THIRD_PARTY_NOTICES.md.

use std::collections::BTreeSet;

use donat_metadata::KnowledgeExample;
use serde_json::{Map as JsonMap, Value as Json};

/// What a text adds to its score by containing the whole question.
const WHOLE_QUESTION_BONUS: usize = 5;

/// The words of a text: it is lower-cased, every unbroken run of `a`–`z` and
/// `0`–`9` is a word, and a run of one character is dropped.
pub(super) fn tokens(text: &str) -> BTreeSet<String> {
    let lower = text.to_lowercase();
    lower
        .split(|ch: char| !(ch.is_ascii_lowercase() || ch.is_ascii_digit()))
        .filter(|token| token.len() >= 2)
        .map(str::to_string)
        .collect()
}

/// A text a question is matched against, read once: its words, and the phrase
/// a whole question is looked for in, lower-cased. Built when the engine
/// compiles its state, so that answering a question only scores.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Document {
    words: BTreeSet<String>,
    phrase: String,
}

impl Document {
    /// A text found by its own words, and as a phrase.
    pub(super) fn of(text: &str) -> Self {
        Self {
            words: tokens(text),
            phrase: text.to_lowercase(),
        }
    }

    /// A worked example: found by the words of its question and by those of
    /// the call it pairs the question with — the tool's name and its
    /// arguments as they would be sent — and, as a phrase, by its question.
    pub(super) fn of_example(example: &KnowledgeExample) -> Self {
        Self::of_call(&example.question, &example.tool, &example.arguments)
    }

    /// A question paired with a tool call, whoever wrote the pair: an example
    /// from a knowledge file and a pair an agent stored are found by the same
    /// words, so the two are ranked on one scale.
    pub(super) fn of_call(question: &str, tool: &str, arguments: &JsonMap<String, Json>) -> Self {
        let arguments = serde_json::to_string(arguments).unwrap_or_default();
        let mut words = tokens(question);
        words.extend(tokens(&format!("{tool} {arguments}")));
        Self {
            words,
            phrase: question.to_lowercase(),
        }
    }
}

/// A question, read once: its words, and the whole of it trimmed and
/// lower-cased.
pub(super) struct Question {
    tokens: BTreeSet<String>,
    lower: String,
}

impl Question {
    pub(super) fn new(question: &str) -> Self {
        Self {
            tokens: tokens(question),
            lower: question.trim().to_lowercase(),
        }
    }

    /// How well a text answers the question: the number of the question's
    /// words among the text's, and five more when its phrase contains the
    /// whole question.
    pub(super) fn score(&self, document: &Document) -> usize {
        let mut score = self.tokens.intersection(&document.words).count();
        if !self.lower.is_empty() && document.phrase.contains(&self.lower) {
            // The whole question inside the text ranks highest.
            score += WHOLE_QUESTION_BONUS;
        }
        score
    }
}

/// The best of `scored`: what scored nothing is dropped, the rest is ordered
/// by score, highest first, then by `key`, and cut to `limit`.
pub(super) fn rank<T, K: Ord>(
    scored: impl Iterator<Item = (usize, T)>,
    limit: usize,
    key: impl Fn(&T) -> K,
) -> Vec<(usize, T)> {
    let mut scored: Vec<(usize, T)> = scored.filter(|(score, _)| *score > 0).collect();
    // The sort is stable: what ties on score and key keeps the order it came in.
    scored.sort_by(|(a_score, a), (b_score, b)| {
        b_score.cmp(a_score).then_with(|| key(a).cmp(&key(b)))
    });
    scored.truncate(limit);
    scored
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use serde_json::json;

    use super::*;

    fn words(text: &str) -> Vec<String> {
        tokens(text).into_iter().collect()
    }

    fn example(question: &str, tool: &str, arguments: Json) -> KnowledgeExample {
        KnowledgeExample {
            id: "example:test".to_string(),
            path: PathBuf::from("knowledge/examples/test.md"),
            question: question.to_string(),
            tool: tool.to_string(),
            arguments: arguments.as_object().expect("an object").clone(),
            roles: vec!["user".to_string()],
            tags: Vec::new(),
            source: None,
            notes: String::new(),
        }
    }

    fn shop() -> Vec<KnowledgeExample> {
        vec![
            example(
                "Which pets are available?",
                "pets_available",
                json!({ "limit": 2 }),
            ),
            example(
                "Which pets have we sold?",
                "pets_lookup",
                json!({ "where": { "status": { "_eq": "sold" } }, "order_by": { "id": "asc" } }),
            ),
            example(
                "Which dogs do we have?",
                "pets_by_category",
                json!({ "category": "dog" }),
            ),
        ]
    }

    fn example_tokens(example: &KnowledgeExample) -> BTreeSet<String> {
        Document::of_example(example).words
    }

    /// The worked examples most like `question`, best first, each with its
    /// score: what `recall_queries` does with documents built ahead of time.
    fn recalled(
        examples: &[KnowledgeExample],
        question: &str,
        limit: usize,
    ) -> Vec<(usize, String)> {
        let documents: Vec<(Document, &KnowledgeExample)> = examples
            .iter()
            .map(|example| (Document::of_example(example), example))
            .collect();
        let question = Question::new(question);
        let scored = documents
            .iter()
            .map(|(document, example)| (question.score(document), *example));
        rank(scored, limit, |example| example.question.as_str())
            .into_iter()
            .map(|(score, example)| (score, example.question.clone()))
            .collect()
    }

    #[test]
    fn ascii_tokens_match_the_reference_rule() {
        // Lower-cased; every unbroken run of a-z and 0-9; runs of two or more.
        assert_eq!(
            words("Which PETS are for sale, right now?"),
            ["are", "for", "now", "pets", "right", "sale", "which"]
        );
        // A one-character run is dropped, digits count, and everything else —
        // an underscore, a dot, a quote — separates.
        assert_eq!(
            words("a pets_lookup v2 x9 {\"_eq\":\"sold\"} I.D. 7"),
            ["eq", "lookup", "pets", "sold", "v2", "x9"]
        );
        // A set: a word said twice is one word.
        assert_eq!(words("pets, pets and more PETS"), ["and", "more", "pets"]);
        // No folding and no stemming: a letter outside a-z is a separator, and
        // an inflected word is another word.
        assert_eq!(words("café pet pets"), ["caf", "pet", "pets"]);
        assert!(words("").is_empty());
        assert!(words("? ! a b c").is_empty());
    }

    #[test]
    fn score_counts_shared_tokens() {
        let question = Question::new("sold dogs by category");
        // `dogs` is in the question of the example; `by` and `category` are in
        // the name of its tool.
        let dogs = &shop()[2];
        assert_eq!(question.score(&Document::of_example(dogs)), 3);
        // `sold` is in the question and in the arguments, and counts once;
        // `by` is in `order_by`.
        let sold = &shop()[1];
        assert_eq!(question.score(&Document::of_example(sold)), 2);
        let available = &shop()[0];
        assert_eq!(question.score(&Document::of_example(available)), 0);

        // The call is searched as it would be sent: the tool, then its
        // arguments as compact JSON.
        assert_eq!(
            example_tokens(available).into_iter().collect::<Vec<_>>(),
            ["are", "available", "limit", "pets", "which"]
        );
    }

    #[test]
    fn whole_question_substring_adds_five() {
        let examples = shop();
        // Every example shares `which` and `pets` — the third through its tool
        // name. The two whose question contains "which pets" score five more.
        assert_eq!(
            recalled(&examples, "  Which pets ", 3),
            [
                (7, "Which pets are available?".to_string()),
                (7, "Which pets have we sold?".to_string()),
                (2, "Which dogs do we have?".to_string()),
            ]
        );
        // The bonus is for the question inside the example's question, not
        // inside its call: `pets_lookup` holds "pets_lookup" and earns nothing.
        assert_eq!(
            recalled(&examples, "pets_lookup", 3),
            [
                (2, "Which pets have we sold?".to_string()),
                (1, "Which dogs do we have?".to_string()),
                (1, "Which pets are available?".to_string()),
            ]
        );
        // A question with no word of its own still matches as a phrase.
        assert_eq!(
            recalled(&examples, "?", 3),
            [
                (5, "Which dogs do we have?".to_string()),
                (5, "Which pets are available?".to_string()),
                (5, "Which pets have we sold?".to_string()),
            ]
        );
    }

    #[test]
    fn ties_break_by_question() {
        let examples = vec![
            example("Zebra pets", "zoo", json!({})),
            example("Aardvark pets", "zoo", json!({})),
            example("Marmot pets", "zoo", json!({})),
        ];
        assert_eq!(
            recalled(&examples, "pets at the zoo", 3),
            [
                (2, "Aardvark pets".to_string()),
                (2, "Marmot pets".to_string()),
                (2, "Zebra pets".to_string()),
            ]
        );
        // A higher score comes first whatever the question.
        assert_eq!(
            recalled(&examples, "zebra pets at the zoo", 2),
            [
                (3, "Zebra pets".to_string()),
                (2, "Aardvark pets".to_string()),
            ]
        );
    }

    #[test]
    fn zero_score_is_dropped() {
        let examples = shop();
        assert!(recalled(&examples, "invoices overdue", 3).is_empty());
        // Only what matched is returned, however large the limit. `dog` is an
        // argument of the call, and as a phrase it is inside "dogs".
        assert_eq!(
            recalled(&examples, "dog", 20),
            [(6, "Which dogs do we have?".to_string())]
        );
        assert!(recalled(&[], "which pets", 3).is_empty());
    }

    #[test]
    fn search_is_deterministic_across_runs() {
        let examples = shop();
        let first = recalled(&examples, "which pets do we have", 3);
        for _ in 0..50 {
            assert_eq!(recalled(&examples, "which pets do we have", 3), first);
        }
        // The order does not depend on the order the examples are held in.
        let mut reversed = examples.clone();
        reversed.reverse();
        assert_eq!(recalled(&reversed, "which pets do we have", 3), first);
    }

    #[test]
    fn rank_cuts_to_the_limit_after_ordering() {
        let scored = vec![(1, "b"), (3, "c"), (0, "z"), (3, "a"), (2, "d")];
        assert_eq!(
            rank(scored.clone().into_iter(), 3, |name| *name),
            [(3, "a"), (3, "c"), (2, "d")]
        );
        assert_eq!(
            rank(scored.into_iter(), 10, |name| *name),
            [(3, "a"), (3, "c"), (2, "d"), (1, "b")]
        );
    }
}
