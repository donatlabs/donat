# Support notes: personal data taken out of a free-text note

Staff write a note on a support ticket — "Call Jane Doe on 212-555-0199 about
the refund." An AI agent helping the support desk may read the ticket, but not
the name or the phone number in it. It reads a copy instead: "Call <PERSON> on
<PHONE_NUMBER> about the refund."

The copy is made by [Microsoft Presidio](https://github.com/microsoft/presidio),
an open-source service that finds personal data in text and replaces it. The
application calls it through two declared connectors, in a declared process.
There is no script and no service of our own.

## What happens

1. Staff write or change a ticket's note (`support_ticket.note`).
2. The table's event trigger runs the command `start_note_redaction` inside
   the engine, as the `redaction_worker` role, for that version of the note.
3. The process `note_redaction`:
   - asks Presidio's **analyzer** where the personal data in the note is;
   - asks Presidio's **anonymizer** to replace each finding with its kind,
     handing it exactly what the analyzer found;
   - stores the result in `support_ticket.note_redacted`.
4. If Presidio is down or refuses, each call is tried five times over about
   fifteen seconds. After that nothing is stored: the redacted copy stays
   empty, and the raw note is never copied into it.

Changing a note drops the copy of the old one at once and redacts the new one.
A redaction that finishes late, for a note that has since changed, writes
nothing and ends normally.

## Limits

- **The copy is only as good as Presidio.** When the analyzer finds nothing,
  the copy is the note as written. A name or number Presidio misses reaches the
  agent. The process asks in English (`language: en`), so names in other
  languages are often missed.
- **A note Presidio could not redact stays unread by the agent until it is
  edited.** The failed process stays in the journal (`donat process inspect
  --source default --instance <id>` shows one); starting it again does
  nothing, because it is keyed on that version of the note. Any edit to the
  note starts a new redaction.
- **The note is kept in the engine's journal.** The process's input and its
  connector calls (the `donat.process_*` tables) and the table's change log
  (`donat.event_log`) hold the note as written. No role reads them, and
  nothing removes those copies, so deleting a ticket does not erase its note
  everywhere.

## Who sees what

| Role | Reads | Writes |
|---|---|---|
| `staff` | every ticket, the note and its redacted copy | subject and note |
| `agent` | every ticket's subject and redacted copy — never the note | nothing |
| `redaction_worker` | nothing | the redacted copy, through its command |

The note is not in the agent's schema at all: it cannot select it, filter by
it, or sort by it.

The note never reaches a log: the HTTP connector logs no request or response
body. It does live in the engine's journal, as described under Limits.

## Files

| File | What it says |
|---|---|
| `migrations/V20261130090000__support_ticket.sql` | the table, and the stamp that marks each new version of a note |
| `metadata/databases/default/tables/public_support_ticket.yaml` | the event trigger and each role's permissions |
| `metadata/connectors/presidio-analyzer.yaml` | `POST /analyze` — `{text, language}` in, the findings out |
| `metadata/connectors/presidio-anonymizer.yaml` | `POST /anonymize` — the text and the findings in, the redacted text out |
| `metadata/flows/note-redaction.yaml` | the process: analyze, anonymize, store; a failure stores nothing |
| `metadata/commands/*.yaml` | starting the process, and storing the copy |
| `*_test.yaml` | the tests, beside what they test |

## Running it

Presidio runs as two containers (`mcr.microsoft.com/presidio-analyzer`,
`mcr.microsoft.com/presidio-anonymizer`). Point the engine at them:

```sh
PRESIDIO_ANALYZER_URL=http://presidio-analyzer:3000
PRESIDIO_ANONYMIZER_URL=http://presidio-anonymizer:3000
```

The tests play both services with the test runner's provider stub:

```sh
donat test --app-dir examples/support-notes
```
