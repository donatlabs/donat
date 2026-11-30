//! Whose account a credential held per person is used as.
//!
//! A credential declared `holder: person` — an `mcp.yaml` upstream's or a
//! connector instance's — is the account of the person a verified session
//! names, in their tenant. One function finds that holder for every caller:
//! a live MCP call, the session an approved call was kept with, the route a
//! person connects their own account through, and the caller session a
//! process kept when a person started it. Each reads its own session; all of
//! them find the same row, because the person is read by the declaration's
//! own variable and the tenant is spelled as the tenant registry spells its
//! key — which is also how `donat connector authorize --holder --tenant`
//! wrote it, and how `donat tenancy erase` removes it.

use std::time::Duration;

use donat_metadata::TenancyMetadata;

use super::declaration::Holder;

/// What a claim that names nobody looks like when a token issuer wrote JSON
/// `null` into it.
const NULL_CLAIM: &str = "null";

/// Why a session is nobody's account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NoAccount {
    /// The session names no person by the declaration's variable.
    NoPerson,
    /// A tenanted deployment, and the session names no tenant: nobody's
    /// account, never the untenanted one.
    NoTenant,
    /// The tenant registry could not be read to spell the tenant.
    TenantUnreadable,
}

/// How the tenant of a session is spelled as the tenant registry spells its
/// key: the variable that carries it, and one `SELECT` over `$1::text`.
#[derive(Debug, Clone)]
pub(crate) struct TenantSpelling {
    pub(crate) variable: String,
    select: String,
}

impl TenantSpelling {
    /// The spelling of `tenancy`, read against its source's `catalog`.
    pub(crate) fn resolve(
        tenancy: &TenancyMetadata,
        catalog: &donat_catalog::Catalog,
    ) -> Result<Self, String> {
        let gate = crate::mcp::tenant_gate::ServingGate::resolve(tenancy, catalog)?;
        Ok(Self {
            variable: tenancy.variable.clone(),
            select: format!("SELECT {}", gate.registry_spelling("$1::text")),
        })
    }
}

/// The person `var` names by `person_variable`, in the tenant `tenant` reads
/// from it — the tenant read through `pool` as the registry spells it, the
/// checkout bounded by `budget`, since the pool's own wait has none.
pub(crate) async fn person_holder(
    person_variable: &str,
    tenant: Option<&TenantSpelling>,
    pool: &deadpool_postgres::Pool,
    var: &(dyn Fn(&str) -> Option<String> + Sync),
    budget: Duration,
) -> Result<Holder, NoAccount> {
    let claim = |name: &str| var(name).filter(|value| !value.is_empty() && value != NULL_CLAIM);
    let person = claim(person_variable).ok_or(NoAccount::NoPerson)?;
    let tenant = match tenant {
        None => String::new(),
        Some(spelling) => {
            let claimed = claim(&spelling.variable).ok_or(NoAccount::NoTenant)?;
            let client = tokio::time::timeout(budget, pool.get())
                .await
                .map_err(|_| NoAccount::TenantUnreadable)?
                .map_err(|_| NoAccount::TenantUnreadable)?;
            client
                .query_one(&spelling.select, &[&claimed])
                .await
                .map_err(|_| NoAccount::TenantUnreadable)?
                .get(0)
        }
    };
    Ok(Holder::Person { tenant, person })
}
