//! The tenant gate of an engine table: the one table a request writes that
//! the planner's tenant choke point does not reach.
//!
//! The engine keeps some rows of its own in a tenanted database, such as what
//! an agent stored. Those rows carry the tenant they belong to, and every
//! statement that writes or reads them goes
//! through [`ServingGate::served_key`]: the tenant of a claim, as the
//! registry spells it, while the registry serves that tenant.

use donat_backend::{Dialect, PostgresDialect};
use donat_catalog::Catalog;
use donat_metadata::TenancyMetadata;

/// The tenant registry as the statements name it: where a tenant's row is,
/// and the type its key is compared in.
pub(crate) struct ServingGate {
    /// `"schema"."table"`.
    registry: String,
    key: String,
    /// The key column's type, quoted for a cast.
    key_type: String,
    status: String,
}

impl ServingGate {
    /// Every name here is deploy-time: the registry and its columns are
    /// declared in `tenancy.yaml`, and the key's type is read from the
    /// catalog. They are written as quoted identifiers; no value of a request
    /// is ever part of the statement's text.
    pub(crate) fn resolve(tenancy: &TenancyMetadata, catalog: &Catalog) -> Result<Self, String> {
        let registry = &tenancy.registry;
        let Some(info) = catalog.table(registry.table.schema(), registry.table.name()) else {
            return Err(format!(
                "the tenant registry `{}` does not exist",
                registry.table
            ));
        };
        let column = |name: &str| {
            info.columns
                .iter()
                .find(|column| column.name == name)
                .ok_or_else(|| format!("the registry `{}` has no column `{name}`", registry.table))
        };
        let key = column(&registry.key)?;
        column(&registry.status.column)?;
        let dialect = PostgresDialect;
        Ok(Self {
            registry: format!(
                "{}.{}",
                dialect.quote_ident(registry.table.schema()),
                dialect.quote_ident(registry.table.name())
            ),
            key: dialect.quote_ident(&registry.key),
            key_type: dialect.quote_type_name(key.sql_type()),
            status: dialect.quote_ident(&registry.status.column),
        })
    }

    /// An expression over the text column `claim`: the registry's own text for
    /// the key the claim names, else the claim as it was written, else `''`.
    ///
    /// For a statement that writes many rows at once, each with its own claim,
    /// where one claim the key's type cannot read must not fail the others:
    /// the claim is cast only where `pg_input_is_valid` says it can be. It
    /// asks nothing of the tenant's status — a call a suspended tenant made is
    /// still a call it made — and a claim that names no registered tenant is
    /// kept as written: nobody reads it unless a tenant is registered later
    /// under exactly that key, whose token issuer already named it.
    pub(crate) fn registry_spelling(&self, claim: &str) -> String {
        format!(
            "coalesce((select g.{key}::text from {registry} g where g.{key} = (case when pg_input_is_valid({claim}, {type_literal}) then {claim} end)::{key_type} limit 1), {claim}, '')",
            registry = self.registry,
            key = self.key,
            key_type = self.key_type,
            type_literal = format_args!("'{}'", self.key_type.replace('\'', "''")),
        )
    }

    /// `select …`: the key of the tenant of parameter `tenant`, as the
    /// registry itself spells it, while the registry holds that tenant in one
    /// of the statuses of parameter `statuses` — and no row otherwise.
    ///
    /// This is the gate every tenanted read and write passes, for the one
    /// table the planner's choke point does not reach, and it is also where
    /// a claim becomes a tenant. The claim is compared as a key, cast to the
    /// key's type, so `0B9D…` and `{0b9d…}` name one tenant of a `uuid`
    /// registry and ` 42 ` and `+042` one of an integer registry; what is
    /// kept and read by is the registry's text for that key, so one tenant
    /// has one spelling in the table whatever its tokens say. One row at
    /// most, whether or not the registry's key is declared unique. `indent`
    /// is what the lines of the surrounding statement start with.
    pub(crate) fn served_key(&self, tenant: u8, statuses: u8, indent: &str) -> String {
        format!(
            "select r.{key}::text as tenant\n{indent}from {registry} r\n{indent}where r.{key} = (${tenant}::text)::{key_type}\n{indent}  and r.{status}::text = any (${statuses}::text[])\n{indent}limit 1",
            registry = self.registry,
            key = self.key,
            key_type = self.key_type,
            status = self.status,
        )
    }
}
