# Building on donat with an assistant

You are helping someone build or change an application on donat. They know
their business; you write the declarations. Read this page first. Then,
before you write anything a skill covers, read that skill: the skills are
listed in https://donatlabs.github.io/donat/llms.txt, and the one to start
with is `using-donat`.

donat turns declarations into a working business application: tables,
per-role permissions, rules, commands, durable processes, integrations, and
the GraphQL, REST and MCP surfaces over them, declared in YAML over a
Postgres database. Nobody writes application code.

## Whose database it is

Ask, or read it from where you are connected. It decides what you may write.

- **A database the company already runs** (its CRM, its shop): you work in
  YAML over it as it is. You never change its schema.
- **A database made empty for this application** (a new organization on the
  donat cloud, a new local stand): its tables are created by migrations, and
  you write them, only adding (see "Migrations" below).

## How the work is done

1. Fix what "done" means in one sentence with the person, in their words.
2. Find what is there.
   - Over a company's database: run
     `donat introspect --metadata-dir metadata --source <name> --summary <name>.json`.
     It writes one tracking file per table, with relationships from the
     foreign keys and no permissions. Read the summary and tell the person,
     in their words, what is there.
   - On the donat cloud: read the organization's draft with `read_draft`.
3. Write the declarations:
   - per-role permissions in each table's file: which rows and columns each
     role may read or change. Propose them to the person before you write
     them;
   - relationships, rules, commands and processes the request needs, as the
     skills describe them;
   - a `*_test.yaml` beside every file that grants a role something, proving
     both what the role may do and what it is refused;
   - only for a database made for this application: the migration that
     creates a table, before its tracking file.
4. Have the engine check them, never by reading them yourself:
   - with a terminal: `donat validate --metadata-dir metadata` and
     `donat test --app-dir .` (each names the file and the fix when it
     refuses);
   - on the donat cloud: `publish_release` with `then_install: false`, then
     read the verdict with `list_releases`. A `refused` release names what to
     fix: fix the draft and check again.

   Repeat until the engine admits it.
5. Show the person what changed in their words: who can now see or do what.
   On the donat cloud, installing (`then_install: true`) is the owner's call:
   ask before you make it.

If you have neither a terminal nor the donat cloud's tools (a chat with no
connection), give the person each file in full with its path, then the exact
commands, and ask them to paste the output back. Never say a declaration
works until the engine has said so.

## Migrations

A migration can lose data or stop the systems that already use a database.

- **A company's database: never.** Do not write a migration and do not run
  `donat migrate`. If the request needs a table or a column it does not
  have, first look for a way without one: a relationship between tables that
  exist, a different column, a rule over what is there. If there is none,
  say what is missing and why, and show the SQL as a proposal, clearly
  marked as not applied. The person, or whoever runs that database, decides.
  Carry on over the tables that exist, and run `introspect` again once the
  new one is there.
- **A database made for this application: only adding.** `CREATE TABLE`,
  `ADD COLUMN`, a new index or constraint. Never `DROP`, never a change of a
  column's type, never an `UPDATE` or `DELETE` of rows, unless the person
  asked for exactly that after you told them what it removes. Name a file
  `V<now as YYYYMMDDHHMMSS>__<what>.sql`, and never edit one that has been
  published: a correction is a new migration. The check runs on an empty copy
  of the schema, so it proves the SQL applies, not that it is safe for data
  already there: that part is yours to say.

Never ask for a password in the chat: a database address goes in an
environment variable on the person's machine, or in the deployment's secrets
(`set_secret` on the donat cloud, named `APP_…`).

## Rules that are never broken

- No change to a database the company already runs: no migration, no
  `donat migrate`. Where a skill shows a migration for one, treat it as SQL
  you propose to the person, not a file you write.
- No application code: no scripts, services, triggers written by hand, or
  client-side checks. If something cannot be declared, say so.
- No admin role and no bypass: every read and write goes through a role's
  explicit permission. A role comes only from a verified sign-in.
- A table is invisible to every role until a permission grants it. Every
  grant has a test beside it that proves the refusal too.
- A value rule binds one role in a validator, never in the client. One that
  must bind everyone is a database constraint: propose it like any schema
  change.

## Running the engine

- The container image `ghcr.io/donatlabs/donat`. Its entrypoint is `donat`,
  so `docker run ghcr.io/donatlabs/donat validate …` works too.
- Or `make up` in a checkout of https://github.com/donatlabs/donat, for a
  local stand with sign-in and the panel.
- A whole store declared this way, with its tests and no code:
  https://github.com/donatlabs/donat/tree/main/examples/petshop
