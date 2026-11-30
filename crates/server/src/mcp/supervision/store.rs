//! Where a call that waits for a person is kept: `donat.approval_request` in
//! the database of the one source every supervised tool writes, and the fixed
//! statements that write and read it.
//!
//! Every statement is written once, when the engine compiles its state, from
//! deploy-time names only. Every value of a request — the role, the person,
//! the tenant, the arguments, the session — is a parameter. In a tenanted
//! deployment each statement reaches the table through the serving gate
//! ([`ServingGate::served_key`]): the tenant of the claim, as the registry
//! spells it, while the registry serves that tenant, and no row otherwise.

use std::collections::HashMap;

use donat_catalog::Catalog;
use donat_metadata::Metadata;
use donat_schema::Session;

use crate::mcp::tenant_gate::ServingGate;
use crate::state::{Engine, SourceRuntime};

/// What a claim that is present and says nothing becomes in a session: a
/// token's `"sub": null` is carried as this text.
const NULL_CLAIM: &str = "null";

/// A `timestamptz` column as the tools show a time: UTC, to the second,
/// `2026-12-06T10:00:00Z`.
fn utc(column: &str) -> String {
    format!("to_char({column} at time zone 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"')")
}

/// `select … as tenant`: the tenant parameter `tenant` names — through the
/// serving gate in a tenanted deployment, as itself (`''`) otherwise.
fn caller(gate: Option<&ServingGate>, tenant: u8, statuses: u8, indent: &str) -> String {
    match gate {
        Some(gate) => gate.served_key(tenant, statuses, indent),
        None => format!("select ${tenant}::text as tenant"),
    }
}

/// What a supervised call needs that was decided when the engine compiled its
/// state: whose a request is, where it is kept, and the statements that keep
/// and read it.
#[derive(Debug)]
pub(crate) struct ApprovalStore {
    /// The Postgres source whose database holds `donat.approval_request`.
    pub(super) source: String,
    /// The session variable that names a person, as a session spells it.
    pub(super) subject: String,
    /// The registry statuses a tenant is served in, in a tenanted deployment:
    /// every statement's last parameter. Without tenancy there is none.
    pub(super) serving: Option<Vec<String>>,
    /// §6.3 (1): a request of this very call that lapsed is no longer
    /// waiting.
    pub(super) expire_lapsed: String,
    /// §6.3 (2): keep the request, unless the same call already waits.
    pub(super) keep: String,
    /// §6.3 (3): the request that already waits, and whether the caller's
    /// tenant is served at all.
    pub(super) waiting: String,
    /// §8: one person's own requests at one desk, newest first.
    pub(super) list_mine: String,
    /// §9.1: what waits for one approver, oldest first.
    pub(super) list_pending: String,
    /// §9.2: reject one waiting request.
    pub(super) reject: String,
    /// §9.4 (2): claim one waiting request, locking it until the approval's
    /// transaction ends.
    pub(super) claim: String,
}

impl ApprovalStore {
    /// The store of `source`, or nothing when its database was not read — a
    /// `donat validate` of another source, where no call is answered.
    ///
    /// A tenanted deployment whose registry cannot be read is refused: without
    /// its key's type the serving gate cannot be written, and a request kept
    /// without the gate would be one a suspended tenant can still make.
    pub(super) fn compile(
        metadata: &Metadata,
        catalogs: &HashMap<String, Catalog>,
        source: &str,
    ) -> Result<Option<Self>, String> {
        let Some(catalog) = catalogs.get(source) else {
            return Ok(None);
        };
        let gate = metadata
            .tenancy
            .as_ref()
            .map(|tenancy| ServingGate::resolve(tenancy, catalog))
            .transpose()?;
        let gate = gate.as_ref();
        let subject = metadata
            .mcp
            .approvals
            .as_ref()
            .map_or(
                donat_metadata::supervision::DEFAULT_APPROVALS_SUBJECT,
                |approvals| approvals.subject.as_str(),
            )
            .to_ascii_lowercase();
        Ok(Some(Self {
            source: source.to_string(),
            subject,
            serving: metadata
                .tenancy
                .as_ref()
                .map(|tenancy| tenancy.registry.status.serving.clone()),
            expire_lapsed: expire_lapsed_statement(gate),
            keep: keep_statement(gate),
            waiting: waiting_statement(gate),
            list_mine: list_mine_statement(gate),
            list_pending: list_pending_statement(gate),
            reject: reject_statement(gate),
            claim: claim_statement(gate),
        }))
    }

    /// The person a request speaks for, when it says: the value of the
    /// session variable that names a person. Nobody when the variable is
    /// missing, empty, or the text a JSON `null` claim is carried as.
    pub(super) fn subject_of<'a>(&self, session: &'a Session) -> Option<&'a str> {
        session
            .var(&self.subject)
            .filter(|subject| !subject.is_empty() && *subject != NULL_CLAIM)
    }

    /// The pool of the source the table is in.
    pub(super) fn pool<'a>(
        &self,
        engine: &'a Engine,
    ) -> Result<&'a deadpool_postgres::Pool, String> {
        match engine.runtimes.get(&self.source) {
            Some(SourceRuntime::Postgres { pool, .. }) => Ok(pool),
            _ => Err(format!("source `{}` has no Postgres pool", self.source)),
        }
    }
}

/// The predicate that names one call of one person at one desk in one tenant:
/// `r` is the request, `c` the caller's tenant. `$1` role, `$2` subject, `$4`
/// tool, `$5` arguments. `jsonb::text` is canonical — keys in jsonb's order —
/// so the same arguments in any key order are one call.
const THIS_CALL: &str = "r.requester_role = $1::text and r.requester_subject = $2::text
   and r.tool = $4::text and r.call_hash = sha256(convert_to($5::jsonb::text, 'UTF8'))";

/// §6.3 (1). Parameters: `$1` role, `$2` subject, `$3` tenant claim, `$4`
/// tool, `$5` arguments and, with a serving gate, `$6` the serving statuses.
fn expire_lapsed_statement(gate: Option<&ServingGate>) -> String {
    format!(
        "\
update donat.approval_request r
   set status = 'expired'
  from ({caller}) c
 where {THIS_CALL}
   and r.tenant = c.tenant
   and r.status = 'pending' and r.expires_at <= now()",
        caller = caller(gate, 3, 6, "        "),
    )
}

/// §6.3 (2). Parameters: `$1` role, `$2` subject, `$3` tenant claim, `$4`
/// tool, `$5` arguments, `$6` session, `$7` days to expiry, `$8` `$9` `$10`
/// the row, issue time and tenant of a session this engine issued (null for
/// any other), `$11` `$12` the connection and the access key that session is
/// (null for a session that is neither), `$13` the most calls one person may
/// have waiting, with a serving gate `$14` the serving statuses, and last —
/// `$14` without a gate, `$15` with one — the reason the person gave, or null.
/// A request of the same call that waits already keeps the reason it was
/// first asked with.
///
/// Nothing is written for a tenant the registry does not serve: `c` is then
/// empty. Nothing is written for a person who already has `$13` calls
/// waiting in this tenant, unless this very call is one of them. A waiting
/// request of the same call — the unique index on waiting requests says which
/// — keeps its id, and takes the session it is asked under now when that
/// session differs from the one it was kept with: the call is to run as the
/// person's latest verified word, not under claims their token no longer
/// carries. Nothing is returned when the call waits already under the same
/// session.
fn keep_statement(gate: Option<&ServingGate>) -> String {
    format!(
        "\
with c as (
    {caller}
)
insert into donat.approval_request
       (tool, arguments, call_hash, requester_role, requester_subject, tenant,
        session_json, expires_at, engine_user_id, engine_issued_at, engine_tenant,
        engine_grant_id, engine_key_id, reason)
select $4::text, $5::jsonb, sha256(convert_to($5::jsonb::text, 'UTF8')), $1::text, $2::text,
       c.tenant, $6::jsonb, now() + make_interval(days => $7::int),
       $8::text, $9::bigint, $10::text, $11::text::uuid, $12::text::uuid, ${reason}::text
  from c
 where {waiting_of_person} < $13::bigint
    or exists (select 1 from donat.approval_request r
                where {THIS_CALL}
                  and r.tenant = c.tenant
                  and r.status = 'pending' and r.expires_at > now())
on conflict (requester_role, requester_subject, tenant, tool, call_hash)
   where status = 'pending'
do update set session_json = excluded.session_json,
              engine_user_id = excluded.engine_user_id,
              engine_issued_at = excluded.engine_issued_at,
              engine_tenant = excluded.engine_tenant,
              engine_grant_id = excluded.engine_grant_id,
              engine_key_id = excluded.engine_key_id
        where approval_request.session_json is distinct from excluded.session_json
           or approval_request.engine_user_id is distinct from excluded.engine_user_id
           or approval_request.engine_issued_at is distinct from excluded.engine_issued_at
           or approval_request.engine_tenant is distinct from excluded.engine_tenant
           or approval_request.engine_grant_id is distinct from excluded.engine_grant_id
           or approval_request.engine_key_id is distinct from excluded.engine_key_id
returning id, {expires} as expires_at",
        caller = caller(gate, 3, 14, "    "),
        waiting_of_person = waiting_of_person("c.tenant"),
        expires = utc("expires_at"),
        reason = if gate.is_some() { 15 } else { 14 },
    )
}

/// How many calls the person `$2` has waiting, undecided and not expired, in
/// the tenant `tenant`: what the ceiling on one person's queue counts.
fn waiting_of_person(tenant: &str) -> String {
    format!(
        "(select count(*) from donat.approval_request w
         where w.requester_subject = $2::text and w.tenant = {tenant}
           and w.status = 'pending' and w.expires_at > now())"
    )
}

/// §6.3 (3), asked only when (2) kept nothing. Parameters as (1).
///
/// A new statement takes a new snapshot, so it sees a concurrent first request
/// that (2) waited for and then skipped. One row always: whether the caller's
/// tenant is served, the waiting request when there is one, and how many calls
/// the person has waiting — what (2) held them to.
fn waiting_statement(gate: Option<&ServingGate>) -> String {
    format!(
        "\
with c as (
    {caller}
)
select exists (select 1 from c) as serving, r.id, {expires} as expires_at,
       {waiting_of_person} as waiting
  from (select 1) one
  left join donat.approval_request r
    on {THIS_CALL}
   and r.tenant = (select tenant from c)
   and r.status = 'pending' and r.expires_at > now()",
        caller = caller(gate, 3, 6, "    "),
        expires = utc("r.expires_at"),
        waiting_of_person = waiting_of_person("(select tenant from c)"),
    )
}

/// A request's status as the tools report it: a waiting request past its
/// expiry is expired, whether or not the sweep has reached it.
const STATUS: &str =
    "case when r.status = 'pending' and r.expires_at <= now() then 'expired' else r.status end";

/// §8. Parameters: `$1` role, `$2` subject, `$3` tenant claim, `$4` one
/// request's id or null, `$5` one status or null, `$6` the most rows and, with
/// a serving gate, `$7` the serving statuses.
///
/// Scoped by the role, the person and the tenant of the session: the role is
/// a desk, as it is for what an agent stores. Why an approval made nothing is
/// read only while the request still waits: a request rejected or expired
/// since does not wait for approval again.
fn list_mine_statement(gate: Option<&ServingGate>) -> String {
    format!(
        "\
select r.id, r.tool, r.arguments, {STATUS} as status,
       {created} as requested_at, {expires} as expires_at, {decided} as decided_at,
       r.decider_role, r.decider_subject, r.rejection, r.result, r.result_omitted, r.error,
       r.reason,
       case when r.status = 'pending' and r.expires_at > now() then r.not_made end as not_made
  from donat.approval_request r, ({caller}) c
 where r.requester_role = $1::text and r.requester_subject = $2::text and r.tenant = c.tenant
   and ($4::uuid is null or r.id = $4::uuid)
   and ($5::text is null or {STATUS} = $5::text)
 order by r.created_at desc, r.id desc
 limit $6::bigint",
        caller = caller(gate, 3, 7, "        "),
        created = utc("r.created_at"),
        expires = utc("r.expires_at"),
        decided = utc("r.decided_at"),
    )
}

/// What one approver may decide, of request `r`: a request of the approver's
/// tenant `c`, still waiting and not expired, asked by somebody else, of a
/// `(tool, requester role)` pair the approver's role may decide. `subject`,
/// `tools` and `roles` are the parameters holding the approver's subject and
/// the two parallel lists of pairs.
fn decidable(subject: u8, tools: u8, roles: u8) -> String {
    format!(
        "r.tenant = c.tenant
   and r.status = 'pending' and r.expires_at > now()
   and r.requester_subject <> ${subject}::text
   and (r.tool, r.requester_role) in (select * from unnest(${tools}::text[], ${roles}::text[]))"
    )
}

/// §9.1. Parameters: `$1` the approver's subject, `$2` and `$3` the tools and
/// requester roles the approver's role may decide, `$4` tenant claim, `$5` the
/// most rows, `$6` and `$7` the cursor — the time in microseconds since the
/// epoch and the id of the last row a previous page read, or nulls for the
/// first page — and, with a serving gate, `$8` the serving statuses.
///
/// The cursor is a key of the order, so a page goes on exactly after the last
/// row the previous one read — including a row the re-proof then left out: a
/// call that no longer proves cannot hide the ones after it.
fn list_pending_statement(gate: Option<&ServingGate>) -> String {
    format!(
        "\
select r.id, r.tool, r.arguments, r.requester_role, r.requester_subject, r.reason,
       {created} as requested_at, {expires} as expires_at,
       (extract(epoch from r.created_at) * 1000000)::bigint as created_us
  from donat.approval_request r, ({caller}) c
 where {decidable}
   and ($6::bigint is null
        or (r.created_at, r.id) > (timestamptz 'epoch' + $6::bigint * interval '1 microsecond',
                                   $7::uuid))
 order by r.created_at, r.id
 limit $5::bigint",
        caller = caller(gate, 4, 8, "        "),
        decidable = decidable(1, 2, 3),
        created = utc("r.created_at"),
        expires = utc("r.expires_at"),
    )
}

/// §9.2. Parameters: `$1` id, `$2` the decider's role, `$3` the decider's
/// subject, `$4` reason, `$5` and `$6` the tools and requester roles the
/// decider's role may decide, `$7` tenant claim and, with a serving gate, `$8`
/// the serving statuses.
///
/// A request that is not the approver's to decide — unknown, another
/// tenant's, decided, expired, their own, asked at their desk — is not
/// touched, and nothing is returned: the same answer for all of them.
fn reject_statement(gate: Option<&ServingGate>) -> String {
    format!(
        "\
update donat.approval_request r
   set status = 'rejected', decided_at = now(),
       decider_role = $2::text, decider_subject = $3::text, rejection = $4::text
  from ({caller}) c
 where r.id = $1::uuid
   and {decidable}
returning r.id",
        caller = caller(gate, 7, 8, "        "),
        decidable = decidable(3, 5, 6),
    )
}

/// §9.4 (2). Parameters: `$1` id, `$2` the approver's subject, `$3` and `$4`
/// the tools and requester roles the approver's role may decide, `$5` tenant
/// claim and, with a serving gate, `$6` the serving statuses.
///
/// The row is locked until the approval's transaction ends. A second approval
/// or a rejection of the same id waits for that lock and then, under `READ
/// COMMITTED`, re-checks its predicate on the row as the first left it — no
/// longer waiting — and finds nothing.
fn claim_statement(gate: Option<&ServingGate>) -> String {
    format!(
        "\
select r.id, r.tool, r.arguments, r.requester_role, r.requester_subject, r.session_json,
       r.engine_user_id, r.engine_issued_at, r.engine_tenant,
       r.engine_grant_id::text as engine_grant_id, r.engine_key_id::text as engine_key_id
  from donat.approval_request r, ({caller}) c
 where r.id = $1::uuid
   and {decidable}
   for update of r",
        caller = caller(gate, 5, 6, "        "),
        decidable = decidable(2, 3, 4),
    )
}

/// §9.4 (6a), in the approval's transaction, after the call ran. Parameters:
/// `$1` id, `$2` the decider's role, `$3` the decider's subject, `$4` what the
/// call returned, or null when it was too large to keep, `$5` whether it was.
/// Reports one row: the claim holds the row.
pub(super) const MARK_EXECUTED: &str = "\
update donat.approval_request
   set status = 'executed', decided_at = now(), decider_role = $2::text,
       decider_subject = $3::text, result = $4::jsonb, result_omitted = $5::bool
 where id = $1::uuid and status = 'pending'";

/// §9.4 (6b), in the approval's transaction, after the call was refused and
/// rolled back to its savepoint. Parameters: `$1` id, `$2` the decider's
/// role, `$3` the decider's subject, `$4` `{code, message}`.
pub(super) const MARK_FAILED: &str = "\
update donat.approval_request
   set status = 'failed', decided_at = now(), decider_role = $2::text,
       decider_subject = $3::text, error = $4::jsonb
 where id = $1::uuid and status = 'pending'";

/// The first of an upstream call's two transactions (spec 021 §6): the claimed
/// request is decided and marked sent before anything is sent, and why an
/// earlier approval made nothing is no longer said. Parameters: `$1` id, `$2`
/// the decider's role, `$3` the decider's subject.
pub(super) const MARK_DISPATCHED: &str = "\
update donat.approval_request
   set status = 'dispatched', decided_at = now(), decider_role = $2::text,
       decider_subject = $3::text, not_made = null
 where id = $1::uuid and status = 'pending'";

/// The second: what the server answered. `$1` id, `$2` result, `$3` omitted.
pub(super) const MARK_SENT_EXECUTED: &str = "\
update donat.approval_request
   set status = 'executed', result = $2::jsonb, result_omitted = $3::bool
 where id = $1::uuid and status = 'dispatched'";

/// The second: the server refused. `$1` id, `$2` `{code, message}`.
pub(super) const MARK_SENT_FAILED: &str = "\
update donat.approval_request
   set status = 'failed', error = $2::jsonb
 where id = $1::uuid and status = 'dispatched'";

/// The second, when nothing was sent or made: the request waits again, and
/// says why to the person who asked. `$1` id, `$2` `{code, message}`.
pub(super) const MARK_NOT_SENT: &str = "\
update donat.approval_request
   set status = 'pending', decided_at = null, decider_role = null, decider_subject = null,
       not_made = $2::jsonb
 where id = $1::uuid and status = 'dispatched'";

/// The second, when nothing was sent and the same call waits again already:
/// this request ends instead, and the one that waits is the one to read. `$1`
/// id.
pub(super) const MARK_NOT_SENT_EXPIRED: &str = "\
update donat.approval_request
   set status = 'expired', decided_at = null, decider_role = null, decider_subject = null,
       not_made = null
 where id = $1::uuid and status = 'dispatched'";

#[cfg(test)]
mod tests {
    use super::*;

    fn gate() -> ServingGate {
        let tenancy: donat_metadata::TenancyMetadata = serde_yaml::from_str(
            "source: default\nvariable: X-Donat-Tenant-Id\nkey: tenant_id\nregistry:\n  table: { schema: public, name: store }\n  key: id\n  status: { column: status, serving: [active] }\n",
        )
        .expect("tenancy parses");
        let column = |name: &str| donat_catalog::ColumnInfo {
            name: name.to_string(),
            pg_type: "text".to_string(),
            pg_typmod: -1,
            native_type: None,
            nullable: false,
            has_default: false,
        };
        let catalog = Catalog {
            enums: Default::default(),
            tables: std::collections::BTreeMap::from([(
                "public.store".to_string(),
                donat_catalog::TableInfo {
                    schema: "public".to_string(),
                    name: "store".to_string(),
                    relation_kind: donat_catalog::RelationKind::Table,
                    columns: vec![column("id"), column("status")],
                    primary_key: vec!["id".to_string()],
                    unique_keys: vec![],
                    foreign_keys: vec![],
                },
            )]),
            functions: std::collections::BTreeMap::new(),
        };
        ServingGate::resolve(&tenancy, &catalog).expect("the gate resolves")
    }

    #[test]
    fn the_request_statements_without_tenancy() {
        insta::assert_snapshot!("expire_lapsed", expire_lapsed_statement(None));
        insta::assert_snapshot!("keep", keep_statement(None));
        insta::assert_snapshot!("waiting", waiting_statement(None));
    }

    #[test]
    fn the_list_statements_without_tenancy() {
        insta::assert_snapshot!("list_mine", list_mine_statement(None));
        insta::assert_snapshot!("list_pending", list_pending_statement(None));
    }

    #[test]
    fn the_decision_statements_without_tenancy() {
        insta::assert_snapshot!("reject", reject_statement(None));
        insta::assert_snapshot!("claim", claim_statement(None));
        insta::assert_snapshot!("mark_executed", MARK_EXECUTED);
        insta::assert_snapshot!("mark_failed", MARK_FAILED);
    }

    #[test]
    fn the_decision_statements_through_the_serving_gate() {
        let gate = gate();
        insta::assert_snapshot!("reject_gated", reject_statement(Some(&gate)));
        insta::assert_snapshot!("claim_gated", claim_statement(Some(&gate)));
    }

    #[test]
    fn the_list_statements_through_the_serving_gate() {
        let gate = gate();
        insta::assert_snapshot!("list_mine_gated", list_mine_statement(Some(&gate)));
        insta::assert_snapshot!("list_pending_gated", list_pending_statement(Some(&gate)));
    }

    #[test]
    fn the_request_statements_through_the_serving_gate() {
        let gate = gate();
        insta::assert_snapshot!("expire_lapsed_gated", expire_lapsed_statement(Some(&gate)));
        insta::assert_snapshot!("keep_gated", keep_statement(Some(&gate)));
        insta::assert_snapshot!("waiting_gated", waiting_statement(Some(&gate)));
    }
}
