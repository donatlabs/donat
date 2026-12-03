---
type: decision
status: accepted
date: 2026-11-29
features:
  - "[[api-surfaces]]"
---

# An agent remembers facts for its person, and a newer fact closes the older

## Context

`store_query` ([[decisions/016-a-stored-query-belongs-to-the-person-who-stored-it-and-is-proven-again-on-every-read]]) lets an agent
remember which call answered a question. It does not hold what a person told
the agent about the world: "customer 42 pays by bank transfer", "call the
Berlin warehouse after 5pm". An analyst who wants that today would declare a
notes column or a table of their own, and both are wrong. Neither is kept per
person. Neither expires. A table of notes also hands the agent a free-text
write tool over business data.

The roadmap's item 12 (`knowledgebase/platform/research-roadmap-after-agent-features.md`)
asked for fact memory. Graph memory systems keep a fact as an edge with a
period of validity, and a newer fact that contradicts an older one ends the
older. That model answers "what is true now" without losing the history
(register entry `GRAPHITI-DOCS`, behaviour only).

## Decision

Two engine tools, `remember_fact` and `recall_facts`, are served to the roles
`context.store_query` already admits. There is nothing new to declare:
remembering is one capability, and a role that may keep one kind of memory
may keep the other.

- A fact is `about` (what it concerns), `topic` (a word or two, lower-cased)
  and `fact` (one sentence). Each is one line of visible text with a byte
  bound. The model states the fact. No model, embedding or graph runs in the
  engine.
- A fact is kept in `donat.agent_fact`, in the store's source, for the role,
  person and tenant of the verified session. No argument names any of them.
- One statement closes the live fact on the same (about, topic) by setting
  `invalid_at` and inserts the new one. A partial unique index keeps one live
  fact per (role, subject, tenant, about, topic). History stays until expiry.
- `recall_facts` returns live, unexpired facts, newest first, optionally about
  one thing, with `since`.
- Facts expire 90 days after they were remembered, like pairs. The memory
  sweep removes them. (Amended 2026-12-02: both expire after
  `context.store_query.retention_days`, 90 when left out, 1 to 3650. A team
  running an agent for an owner found 90 days too short for what the agent
  learns about customers and suppliers, and the only way out was a manual
  dump into knowledge. Ten years, not "never": a bound keeps the sweep and the
  promise to the person meaningful. Shortening it brings forward the expiry of
what is already kept, on the sweep's next pass; lengthening it applies to what
is written from then on.) `donat memory forget --subject` erases a person's facts,
  and tenant export and erase include `donat.agent_fact` by name.
- `store_problem` requires both engine tables. A database migrated before
  this one is told to run `donat migrate`.

## Alternatives

| Option | Why Not |
|--------|---------|
| A new `context.facts` block with its own roles | Two switches for one capability; the analyst would have to know both exist |
| Free-text notes without topics | Nothing can say an old note is no longer true, so recall returns contradictions |
| Extract facts from conversations inside the engine | Needs a model in the engine; the client's agent already has one and the user's confirmation |
| Embedding search over facts | No vector store in the engine; (about, topic) keys answer the questions agents ask ("what do I know about customer 42") |
| Share facts across people of a role | A person's statement becomes another person's truth without review; sharing is what knowledge files and `donat memory dump` are for |

## Consequences

An agent can be told something once and use it next time, per person and
under the same erasure and tenancy rules as stored queries, with no
declaration beyond the existing block. What it does not do is decide that two
differently worded topics mean the same thing, or contradict across
`about` spellings ("customer 42" vs "Customer #42"). The tool description asks
the agent to reuse the spelling `recall_facts` showed it. The panel's Memory
screen shows a person their own facts.
