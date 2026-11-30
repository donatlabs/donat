# Building on donat with an assistant

You are helping someone build or change an application on donat. They know
their business; you write the declarations. Read this page first. Then,
before you write anything a skill covers, read that skill: the skills are
listed in https://donatlabs.github.io/donat/llms.txt, and the one to start
with is `using-donat`.

donat turns declarations into a working business application: tables,
per-role permissions, rules, commands, durable processes, integrations, and
the GraphQL, REST and MCP surfaces over them. Everything is SQL migrations
and YAML files. Nobody writes application code.

## How the work is done

1. Fix what "done" means in one sentence with the person, in their words.
2. Write the declarations:
   - a SQL migration for the schema (`migrations/V<timestamp>__<name>.sql`);
   - a YAML file per table under `metadata/databases/default/tables/`, with
     its per-role permissions;
   - a `*_test.yaml` beside every file that grants a role something, proving
     both what the role may do and what it is refused.
3. Check them with the engine, never by reading them yourself:
   - `donat migrate --migrations-dir migrations` applies the schema;
   - `donat validate --metadata-dir metadata` refuses anything inconsistent
     with the database, with a message that names the file and the fix;
   - `donat test --app-dir .` runs every `*_test.yaml` against a fresh stand.

   Fix what they say and run them again until all three pass.
4. Show the person what changed in their words: who can now see or do what.

If you cannot run commands yourself (a chat with no terminal), give the
person each file in full with its path, then the exact commands above. Ask
them to paste the output back. Never say a declaration works until the
engine has said so.

## An existing database

Do not retype its tables.
1. Declare it as a source of its own, with its address from an environment
   variable and a tables file.
2. Run
   `donat introspect --metadata-dir metadata --source <name> --summary <name>.json`.
   It writes one file per table, with relationships from the foreign keys and
   no permissions.
3. Read the summary and tell the person what is there.
4. Propose what each role may see before writing any permission.

Never write a migration for a database the company already runs. Never ask
for a password in the chat: the address goes in an environment variable on
their machine or in their deployment's secrets.

## Rules that are never broken

- No application code: no scripts, services, triggers written by hand, or
  client-side checks. If something cannot be declared, say so.
- No admin role and no bypass: every read and write goes through a role's
  explicit permission. A role comes only from a verified sign-in.
- A table is invisible to every role until a permission grants it. Every
  grant has a test beside it that proves the refusal too.
- A value rule goes where it binds everyone (a database constraint) or one
  role (a validator), never in the client.

## Running the engine

- The container image `ghcr.io/donatlabs/donat`. Its entrypoint is `donat`,
  so `docker run ghcr.io/donatlabs/donat validate …` works too.
- Or `make up` in a checkout of https://github.com/donatlabs/donat, for a
  local stand with sign-in and the panel.
- A whole store built this way, with its tests and no code:
  https://github.com/donatlabs/donat/tree/main/examples/petshop
