//! Legacy v1 data API planning (`/v1/query` select/count/insert/update/
//! delete with a role). Reuses the same IR and permission machinery as
//! GraphQL; only the argument syntax differs. As everywhere: no admin
//! role — these planners always run as the request's explicit role.

use donat_backend::capabilities::UpsertKind;
use donat_ir::*;
use donat_metadata::Columns;
use serde_json::Value as Json;

use crate::plan::{
    PlanError, Planner, Session, TableCtx, is_session_var_name, update_permits_column,
};

fn parse_table(args: &Json, path: &str) -> Result<donat_metadata::QualifiedTable, PlanError> {
    let table = args
        .get("table")
        .ok_or_else(|| PlanError::validation(path, "expected a table"))?;
    serde_json::from_value(table.clone())
        .map_err(|e| PlanError::validation(path, format!("cannot parse table: {e}")))
}

impl<'a> Planner<'a> {
    fn v1_table_ctx(
        &self,
        args: &Json,
        session: &Session,
        path: &str,
    ) -> Result<(donat_metadata::QualifiedTable, TableCtx<'a>), PlanError> {
        let table = parse_table(args, path)?;
        let ctx = self
            .table_ctx_by_name(&table, &session.role)
            .ok_or_else(|| {
                PlanError::new(
                    path,
                    "permission-denied",
                    format!(
                        "role \"{}\" does not have permission to select from table \"{table}\"",
                        session.role
                    ),
                )
            })?;
        Ok((table, ctx))
    }

    /// v1 `select`: returns the rows array directly.
    pub fn plan_v1_select(&self, args: &Json, session: &Session) -> Result<SelectQuery, PlanError> {
        let path = "$";
        let (_, ctx) = self.v1_table_ctx(args, session, path)?;
        self.v1_select_on(&ctx, args, session, path)
    }

    fn v1_select_on(
        &self,
        ctx: &TableCtx<'a>,
        args: &Json,
        session: &Session,
        path: &str,
    ) -> Result<SelectQuery, PlanError> {
        let columns = args
            .get("columns")
            .and_then(Json::as_array)
            .ok_or_else(|| PlanError::validation(path, "expected 'columns'"))?;
        let fields = self.v1_output_fields(ctx, columns, session, path)?;

        let mut predicates = vec![];
        if let Some(w) = args.get("where").filter(|w| !w.is_null()) {
            predicates.push(self.parse_bool_exp(w, ctx, session, false, path)?);
        }
        if let Some(p) = self.permission_predicate(ctx, session, path)? {
            predicates.push(p);
        }
        let predicate = match predicates.len() {
            0 => None,
            1 => predicates.pop(),
            _ => Some(BoolExp::And(predicates)),
        };

        let mut limit = args.get("limit").and_then(Json::as_u64);
        let offset = args.get("offset").and_then(Json::as_u64);
        if let Some(perm_limit) = ctx.select_perm_limit() {
            limit = Some(limit.map_or(perm_limit, |l| l.min(perm_limit)));
        }

        let order_by = match args.get("order_by") {
            None | Some(Json::Null) => vec![],
            Some(value) => v1_order_by(ctx, value, path)?,
        };

        Ok(SelectQuery {
            from: FromSource::Table(Table {
                schema: ctx.info.schema.clone(),
                name: ctx.info.name.clone(),
            }),
            fields,
            predicate,
            order_by,
            limit,
            nodes_limit: None,
            offset,
            distinct_on: vec![],
            single: false,
        })
    }

    fn v1_output_fields(
        &self,
        ctx: &TableCtx<'a>,
        columns: &[Json],
        session: &Session,
        path: &str,
    ) -> Result<Vec<OutputField>, PlanError> {
        let mut out = vec![];
        for (idx, item) in columns.iter().enumerate() {
            match item {
                Json::String(name) if name == "*" => {
                    for col in &ctx.info.columns {
                        if ctx.column_raw_allowed(&col.name) {
                            out.push(OutputField {
                                alias: col.name.clone(),
                                value: FieldValue::Column {
                                    column: col.name.clone(),
                                    pg_type: col.sql_type().to_string(),
                                },
                            });
                        }
                    }
                }
                Json::String(name) => {
                    if !ctx.column_raw_allowed(name) {
                        // Donat distinguishes hidden vs unknown columns.
                        if ctx.info.column(name).is_some() {
                            return Err(PlanError::new(
                                &format!("{path}.args.columns[{idx}]"),
                                "permission-denied",
                                format!(
                                    "role \"{}\" does not have permission to select column \"{name}\"",
                                    session.role
                                ),
                            ));
                        }
                        return Err(PlanError::validation(
                            path,
                            format!("column \"{name}\" not found"),
                        ));
                    }
                    let info = ctx.info.column(name).unwrap();
                    out.push(OutputField {
                        alias: name.clone(),
                        value: FieldValue::Column {
                            column: info.name.clone(),
                            pg_type: info.sql_type().to_string(),
                        },
                    });
                }
                Json::Object(obj) => {
                    let name = obj.get("name").and_then(Json::as_str).ok_or_else(|| {
                        PlanError::validation(path, "relationship column needs a name")
                    })?;
                    let Some((remote_table, join)) = self.relationship_target(ctx, name, path)
                    else {
                        return Err(PlanError::validation(
                            path,
                            format!("relationship \"{name}\" not found"),
                        ));
                    };
                    let Some(remote) = self.relationship_ctx(&remote_table, session, false) else {
                        return Err(PlanError::new(
                            path,
                            "permission-denied",
                            format!(
                                "role \"{}\" does not have permission to select from table \"{remote_table}\"",
                                session.role
                            ),
                        ));
                    };
                    let args_json = Json::Object(obj.clone());
                    let query = self.v1_select_on(&remote, &args_json, session, path)?;
                    let is_object = ctx
                        .entry
                        .object_relationships
                        .iter()
                        .any(|r| r.name == name);
                    if is_object {
                        out.push(OutputField {
                            alias: name.to_string(),
                            value: FieldValue::Object {
                                query: SelectQuery {
                                    single: true,
                                    ..query
                                },
                                join,
                            },
                        });
                    } else {
                        out.push(OutputField {
                            alias: name.to_string(),
                            value: FieldValue::Array {
                                query,
                                join,
                                aggregate: false,
                            },
                        });
                    }
                }
                other => {
                    return Err(PlanError::validation(
                        path,
                        format!("unexpected column spec: {other}"),
                    ));
                }
            }
        }
        Ok(out)
    }

    /// v1 `count`: `{ count: N }`.
    pub fn plan_v1_count(&self, args: &Json, session: &Session) -> Result<SelectQuery, PlanError> {
        let path = "$";
        let table = parse_table(args, path)?;
        // Donat's count op reports the permission failure with its own shape.
        let ctx = self.table_ctx_by_name(&table, &session.role).ok_or_else(|| {
            PlanError::new(
                "$.args",
                "permission-denied",
                format!(
                    "select on \"{}\" for role \"{}\" is not allowed. ; \"count\" is only allowed if the role has \"select\" permissions on the table",
                    table.name(),
                    session.role
                ),
            )
        })?;

        let mut predicates = vec![];
        if let Some(w) = args.get("where").filter(|w| !w.is_null()) {
            predicates.push(self.parse_bool_exp(w, ctx_ref(&ctx), session, false, path)?);
        }
        if let Some(p) = self.permission_predicate(&ctx, session, path)? {
            predicates.push(p);
        }
        let predicate = match predicates.len() {
            0 => None,
            1 => predicates.pop(),
            _ => Some(BoolExp::And(predicates)),
        };

        let distinct = args
            .get("distinct")
            .and_then(Json::as_array)
            .map(|cols| {
                cols.iter()
                    .filter_map(|c| c.as_str().map(str::to_string))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();

        Ok(SelectQuery {
            from: FromSource::Table(Table {
                schema: ctx.info.schema.clone(),
                name: ctx.info.name.clone(),
            }),
            fields: vec![OutputField {
                alias: "count".to_string(),
                value: FieldValue::Aggregate {
                    fields: vec![AggregateField {
                        alias: "count".to_string(),
                        op: AggregateOp::Count {
                            distinct: !distinct.is_empty(),
                            columns: distinct,
                        },
                    }],
                },
            }],
            predicate,
            order_by: vec![],
            limit: None,
            nodes_limit: None,
            offset: None,
            distinct_on: vec![],
            single: false,
        })
    }

    /// v1 `update`: `{ affected_rows: N [, returning: [...] ] }`.
    pub fn plan_v1_update(
        &self,
        args: &Json,
        session: &Session,
    ) -> Result<UpdateMutation, PlanError> {
        let path = "$";
        let table = parse_table(args, path)?;
        let ctx = self
            .relationship_ctx(&table, session, true)
            .ok_or_else(|| PlanError::validation(path, format!("table \"{table}\" not tracked")))?;
        let perm = ctx
            .entry
            .update_permissions
            .iter()
            .find(|p| p.role == session.role)
            .map(|p| &p.permission)
            .ok_or_else(|| {
                PlanError::new(
                    path,
                    "permission-denied",
                    format!(
                        "role \"{}\" does not have permission to update table \"{table}\"",
                        session.role
                    ),
                )
            })?;

        let allowed = |col: &str| -> bool {
            ctx.info.column(col).is_some()
                && match &perm.columns {
                    Columns::Star => true,
                    Columns::List(cols) => cols.iter().any(|c| c == col),
                }
        };

        let mut sets = vec![];
        for (key, kind) in [("$set", "set"), ("$inc", "inc"), ("$mul", "mul")] {
            if let Some(Json::Object(map)) = args.get(key) {
                for (col, v) in map {
                    if perm.set.contains_key(col) {
                        return Err(PlanError::new(
                            &format!("{path}.args[\"$set\"]"),
                            "not-supported",
                            format!(
                                "column \"{col}\" is not updatable for role \"{}\"; its value is predefined in permission",
                                session.role
                            ),
                        ));
                    }
                    if !allowed(col) {
                        return Err(PlanError::new(
                            &format!("{path}.args[\"{key}\"]"),
                            "permission-denied",
                            format!(
                                "role \"{}\" does not have permission to update column \"{col}\"",
                                session.role
                            ),
                        ));
                    }
                    let pg_type = ctx.info.column(col).unwrap().sql_type().to_string();
                    let value = Scalar::Json(v.clone());
                    sets.push(match kind {
                        "inc" => SetOp::Inc {
                            column: col.clone(),
                            pg_type,
                            value,
                        },
                        _ => SetOp::Set {
                            column: col.clone(),
                            pg_type,
                            value,
                        },
                    });
                }
            }
        }
        // Update-permission presets are applied on every v1 update.
        for (col, value) in &perm.set {
            let Some(info) = ctx.info.column(col) else {
                continue;
            };
            sets.push(SetOp::Set {
                column: col.clone(),
                pg_type: info.sql_type().to_string(),
                value: Scalar::Json(resolve_preset(value, session)?),
            });
        }

        if sets.is_empty() {
            return Err(PlanError::validation(path, "expected '$set'"));
        }

        let mut predicates = vec![];
        if let Some(w) = args.get("where").filter(|w| !w.is_null()) {
            predicates.push(self.parse_bool_exp(w, &ctx, session, false, path)?);
        }
        // Through the shared helper, not the raw filter: a v1 write is a write,
        // and the tenant bound belongs to the predicate here exactly as it does
        // on the GraphQL path. Building it by hand is how this planner came to
        // be the one surface the bound did not reach.
        if let Some(bounded) = self.write_permission_filter(&perm.filter, &ctx, session, path)? {
            predicates.push(bounded);
        }
        let predicate = match predicates.len() {
            0 => None,
            1 => predicates.pop(),
            _ => Some(BoolExp::And(predicates)),
        };

        let validators = self.resolved_validators(
            &ctx,
            &ctx.entry.update_permissions,
            perm,
            crate::validators::ValidatorOp::Update,
            "$",
        )?;
        // The v1 surface writes the same tables under the same permissions,
        // so it is held to the same value contract. A validator a caller can
        // step around by changing endpoint is not a validator.
        validators.normalize_sets(&mut sets)?;
        let output = self.v1_mutation_output(&ctx, args, session, path)?;
        let file_claims = self.file_claims_for_sets(&ctx.entry.table, &sets, session, "$");

        Ok(UpdateMutation {
            table: Table {
                schema: ctx.info.schema.clone(),
                name: ctx.info.name.clone(),
            },
            sets,
            predicate,
            // The predicate says which rows may change; the check says the row
            // is allowed to exist afterwards, and carries the in-tenant grant
            // with it. Dropping it here left this surface bounded but not
            // authorized — a role with no grant edited rows its predicate
            // admitted. `SessionBoundElsewhere` because the predicate above
            // already states the tenant.
            check: self.write_check_expression(
                perm.check.as_ref().unwrap_or(&Json::Null),
                &ctx,
                session,
                crate::tenancy::CheckAuthorization::Table(donat_metadata::IamOperation::Update),
                crate::tenancy::CheckTenant::SessionBoundElsewhere,
                path,
            )?,
            check_path: "$".to_string(),
            validators: validators.rows,
            file_claims,
            output,
        })
    }

    /// v1 `delete`.
    pub fn plan_v1_delete(
        &self,
        args: &Json,
        session: &Session,
    ) -> Result<DeleteMutation, PlanError> {
        let path = "$";
        let table = parse_table(args, path)?;
        let ctx = self
            .relationship_ctx(&table, session, true)
            .ok_or_else(|| PlanError::validation(path, format!("table \"{table}\" not tracked")))?;
        let perm = ctx
            .entry
            .delete_permissions
            .iter()
            .find(|p| p.role == session.role)
            .map(|p| &p.permission)
            .ok_or_else(|| {
                PlanError::new(
                    path,
                    "permission-denied",
                    format!(
                        "role \"{}\" does not have permission to delete from table \"{table}\"",
                        session.role
                    ),
                )
            })?;

        let mut predicates = vec![];
        if let Some(w) = args.get("where").filter(|w| !w.is_null()) {
            predicates.push(self.parse_bool_exp(w, &ctx, session, false, path)?);
        }
        // Through the shared helper, not the raw filter: a v1 write is a write,
        // and the tenant bound belongs to the predicate here exactly as it does
        // on the GraphQL path. Building it by hand is how this planner came to
        // be the one surface the bound did not reach.
        if let Some(bounded) = self.write_permission_filter(&perm.filter, &ctx, session, path)? {
            predicates.push(bounded);
        }
        let predicate = match predicates.len() {
            0 => None,
            1 => predicates.pop(),
            _ => Some(BoolExp::And(predicates)),
        };

        let output = self.v1_mutation_output(&ctx, args, session, path)?;

        Ok(DeleteMutation {
            check: self.write_check_expression(
                &serde_json::Value::Null,
                &ctx,
                session,
                crate::tenancy::CheckAuthorization::Table(donat_metadata::IamOperation::Delete),
                crate::tenancy::CheckTenant::SessionBoundElsewhere,
                path,
            )?,
            check_path: path.to_string(),
            quota: self.quota_consumption(&ctx, session, false, path)?,
            table: Table {
                schema: ctx.info.schema.clone(),
                name: ctx.info.name.clone(),
            },
            predicate,
            output,
        })
    }

    /// v1 `insert` with a role: permission-checked InsertMutation.
    pub fn plan_v1_insert(
        &self,
        args: &Json,
        session: &Session,
    ) -> Result<InsertMutation, PlanError> {
        let path = "$";
        let table = parse_table(args, path)?;
        let ctx = self
            .relationship_ctx(&table, session, true)
            .ok_or_else(|| PlanError::validation(path, format!("table \"{table}\" not tracked")))?;
        let perm = ctx
            .entry
            .insert_permissions
            .iter()
            .find(|p| {
                p.role == session.role && (!p.permission.backend_only || session.backend_request)
            })
            .map(|p| &p.permission)
            .ok_or_else(|| {
                PlanError::new(
                    "$.args",
                    "permission-denied",
                    // Donat's exact v1 shape, trailing space included.
                    format!(
                        "insert on \"{}\" for role \"{}\" is not allowed. ",
                        table.name(),
                        session.role
                    ),
                )
            })?;

        let objects = args
            .get("objects")
            .and_then(Json::as_array)
            .ok_or_else(|| PlanError::validation(path, "expected 'objects'"))?;
        if objects.is_empty() {
            return Err(PlanError::validation(path, "objects must be non-empty"));
        }

        let mut columns: Vec<String> = vec![];
        for object in objects {
            let Some(map) = object.as_object() else {
                return Err(PlanError::validation(path, "objects must be objects"));
            };
            for key in map.keys() {
                let allowed = match &perm.columns {
                    Columns::Star => ctx.info.column(key).is_some(),
                    Columns::List(cols) => {
                        cols.iter().any(|c| c == key) && ctx.info.column(key).is_some()
                    }
                };
                if !allowed {
                    return Err(PlanError::new(
                        path,
                        "permission-denied",
                        format!(
                            "role \"{}\" does not have permission to insert column \"{key}\"",
                            session.role
                        ),
                    ));
                }
                if !columns.contains(key) {
                    columns.push(key.clone());
                }
            }
        }

        let mut preset_values: Vec<(String, Scalar)> = vec![];
        for (col, value) in &perm.set {
            if ctx.info.column(col).is_none() {
                continue;
            }
            let resolved = resolve_preset(value, session)?;
            if !columns.contains(col) {
                columns.push(col.clone());
            }
            preset_values.push((col.clone(), Scalar::Json(resolved)));
        }
        // The tenant preset, last, so it overrides a declared preset naming the
        // same column as well as the caller's own value — the same order the
        // GraphQL insert applies it in, and for the same reason.
        if let Some((column, _, value)) = self.tenant_preset(&ctx, session, path)? {
            if !columns.contains(&column) {
                columns.push(column.clone());
            }
            preset_values.retain(|(existing, _)| existing != &column);
            preset_values.push((column, Scalar::Json(Json::String(value))));
        }

        let typed_columns: Vec<(String, String)> = columns
            .iter()
            .map(|c| {
                (
                    c.clone(),
                    ctx.info.column(c).unwrap().sql_type().to_string(),
                )
            })
            .collect();
        let mut rows: Vec<Vec<Option<Scalar>>> = objects
            .iter()
            .map(|object| {
                let map = object.as_object().unwrap();
                typed_columns
                    .iter()
                    .map(|(col, _)| {
                        if let Some((_, preset)) = preset_values.iter().find(|(c, _)| c == col) {
                            return Some(preset.clone());
                        }
                        map.get(col).map(|v| Scalar::Json(v.clone()))
                    })
                    .collect()
            })
            .collect();

        // An insert has no predicate, so the check is the only place the bound
        // and the serving gate can go.
        let check = self.write_check_expression(
            &perm.check,
            &ctx,
            session,
            crate::tenancy::CheckAuthorization::Table(donat_metadata::IamOperation::Insert),
            crate::tenancy::CheckTenant::Session,
            path,
        )?;

        // v1 on_conflict: { constraint | constraint_on, action: update|ignore }.
        let mut on_conflict = match args.get("on_conflict") {
            None | Some(Json::Null) => None,
            Some(_) if self.capabilities.upsert == UpsertKind::None => {
                return Err(PlanError::validation(
                    path,
                    "on_conflict is not supported by this backend",
                ));
            }
            Some(oc) => {
                let constraint = oc
                    .get("constraint")
                    .and_then(Json::as_str)
                    .ok_or_else(|| PlanError::validation(path, "on_conflict needs a constraint"))?
                    .to_string();
                let action = oc.get("action").and_then(Json::as_str).unwrap_or("update");
                // `update` names no columns, so the planner chooses them: it
                // re-applies every inserted column *the role may update*. A
                // column outside the update permission — or every column, when
                // the role holds no update permission at all — is not
                // re-applied, because `col = EXCLUDED.col` on an existing row
                // is an update and this is the only permission that admits
                // one. The same permission's filter gates which existing rows
                // may change, and its presets are applied.
                let update_perm =
                    self.resolve_role_perm(&ctx.entry.update_permissions, &session.role, |_| true);
                let mut update_columns = match (action, update_perm) {
                    ("ignore", _) | (_, None) => vec![],
                    (_, Some(permission)) => columns
                        .iter()
                        .filter(|column| update_permits_column(permission, column))
                        .cloned()
                        .collect(),
                };
                let mut predicate = None;
                let mut set_ops = vec![];
                if !update_columns.is_empty()
                    && let Some(update_perm) = update_perm
                {
                    // Through the shared helper for the same reason the
                    // ordinary predicate is: this branch updates an *existing*
                    // row, and without the tenant bound a caller colliding on a
                    // key that does not include the tenant overwrites another
                    // tenant's row and takes it.
                    if let Some(filter) =
                        self.write_permission_filter(&update_perm.filter, &ctx, session, path)?
                    {
                        predicate = Some(match predicate.take() {
                            Some(existing) => BoolExp::And(vec![existing, filter]),
                            None => filter,
                        });
                    }
                    for (col, value) in &update_perm.set {
                        let Some(info) = ctx.info.column(col) else {
                            continue;
                        };
                        set_ops.push(SetOp::Set {
                            column: col.clone(),
                            pg_type: info.sql_type().to_string(),
                            value: Scalar::Json(resolve_preset(value, session)?),
                        });
                    }
                    // Last, and confined to this branch. The tenant is now one
                    // of the inserted `columns`, so `update_columns` would
                    // otherwise carry `tenant_id = EXCLUDED.tenant_id` and let
                    // a colliding write move an existing row into the caller's
                    // tenant. Adding it unconditionally is equally wrong: on an
                    // insert-or-ignore it would turn DO NOTHING into a DO
                    // UPDATE, on the one branch the bound above does not guard.
                    if let Some((column, pg_type, value)) =
                        self.tenant_preset(&ctx, session, path)?
                    {
                        update_columns.retain(|existing| existing != &column);
                        set_ops.retain(|op| {
                            !matches!(op, SetOp::Set { column: existing, .. } if existing == &column)
                        });
                        set_ops.push(SetOp::Set {
                            column,
                            pg_type,
                            value: Scalar::Json(Json::String(value)),
                        });
                    }
                }
                Some(OnConflict {
                    constraint,
                    update_columns,
                    predicate,
                    set_ops,
                })
            }
        };

        let mut validators = self.resolved_validators(
            &ctx,
            &ctx.entry.insert_permissions,
            perm,
            crate::validators::ValidatorOp::Insert,
            "$",
        )?;
        // An upsert writes its DO UPDATE rows under the role's update
        // permission — whose columns, filter and presets this path already
        // merged above — so it is held to that permission's value contract
        // too, exactly as the GraphQL upsert is (`plan_mutation.rs`). Holding
        // it to both lists is the only choice that cannot under-enforce:
        // which branch a row took is not visible to the gate.
        if on_conflict
            .as_ref()
            .is_some_and(|conflict| !conflict.update_columns.is_empty())
            && let Some(update_perm) =
                self.resolve_role_perm(&ctx.entry.update_permissions, &session.role, |_| true)
        {
            let update_validators = self.resolved_validators(
                &ctx,
                &ctx.entry.update_permissions,
                update_perm,
                crate::validators::ValidatorOp::UpsertUpdate,
                "$",
            )?;
            validators.rows.extend(update_validators.rows);
            validators.phone.extend(update_validators.phone);
        }
        validators.normalize_rows(&typed_columns, &mut rows)?;
        // The DO UPDATE branch's presets land in the same columns as the rows,
        // so one number gets one spelling whichever branch wrote it.
        if let Some(conflict) = on_conflict.as_mut() {
            validators.normalize_sets(&mut conflict.set_ops)?;
        }
        let output = self.v1_mutation_output(&ctx, args, session, path)?;
        let file_claims = self.file_claims(&ctx.entry.table, &typed_columns, &rows, session, "$");

        Ok(InsertMutation {
            quota: self.quota_consumption(&ctx, session, true, path)?,
            table: Table {
                schema: ctx.info.schema.clone(),
                name: ctx.info.name.clone(),
            },
            columns: typed_columns,
            rows,
            nested_object_inserts: vec![],
            on_conflict,
            check,
            check_path: "$".to_string(),
            validators: validators.rows,
            file_claims,
            output,
        })
    }

    /// `returning` columns of a v1 mutation, if requested.
    fn v1_mutation_output(
        &self,
        ctx: &TableCtx<'a>,
        args: &Json,
        session: &Session,
        path: &str,
    ) -> Result<MutationOutput, PlanError> {
        let mut fields = vec![MutationResponseField::AffectedRows {
            alias: "affected_rows".to_string(),
        }];
        if let Some(cols) = args.get("returning").and_then(Json::as_array) {
            // Returning requires select permission.
            let table = donat_metadata::QualifiedTable::Qualified {
                schema: ctx.info.schema.clone(),
                name: ctx.info.name.clone(),
            };
            let Some(select_ctx) = self.relationship_ctx(&table, session, false) else {
                return Err(PlanError::new(
                    path,
                    "permission-denied",
                    format!(
                        "role \"{}\" does not have permission to select from table \"{table}\"",
                        session.role
                    ),
                ));
            };
            let specs = self.v1_output_fields(&select_ctx, cols, session, path)?;
            fields.push(MutationResponseField::Returning {
                alias: "returning".to_string(),
                fields: specs,
            });
        }
        Ok(MutationOutput::Response(fields))
    }
}

fn ctx_ref<'b, 'a>(ctx: &'b TableCtx<'a>) -> &'b TableCtx<'a> {
    ctx
}

fn resolve_preset(value: &Json, session: &Session) -> Result<Json, PlanError> {
    match value {
        Json::String(s) if is_session_var_name(s) => {
            let v = session.var(s).ok_or_else(|| {
                PlanError::new(
                    "$",
                    "not-found",
                    format!("missing session variable: \"{}\"", s.to_ascii_lowercase()),
                )
            })?;
            Ok(Json::String(v.to_string()))
        }
        other => Ok(other.clone()),
    }
}

/// v1 order_by: `["+col", "-col"]` or `[{column, type, nulls}]` or a single
/// such value.
fn v1_order_by(ctx: &TableCtx, value: &Json, path: &str) -> Result<Vec<OrderBy>, PlanError> {
    let items: Vec<&Json> = match value {
        Json::Array(items) => items.iter().collect(),
        other => vec![other],
    };
    let mut out = vec![];
    for item in items {
        let (column, descending, nulls_first) = match item {
            Json::String(s) => {
                let (desc, name) = match s.strip_prefix('-') {
                    Some(rest) => (true, rest),
                    None => (false, s.strip_prefix('+').unwrap_or(s)),
                };
                (name.to_string(), desc, None)
            }
            Json::Object(obj) => {
                let column = obj
                    .get("column")
                    .and_then(Json::as_str)
                    .ok_or_else(|| PlanError::validation(path, "order_by needs a column"))?
                    .to_string();
                let descending = obj.get("type").and_then(Json::as_str) == Some("desc");
                let nulls_first = obj
                    .get("nulls")
                    .and_then(Json::as_str)
                    .map(|n| n == "first");
                (column, descending, nulls_first)
            }
            _ => return Err(PlanError::validation(path, "bad order_by")),
        };
        if !ctx.column_raw_allowed(&column) {
            return Err(PlanError::validation(
                path,
                format!("column \"{column}\" not found"),
            ));
        }
        let direction = if descending {
            OrderDirection::Desc
        } else {
            OrderDirection::Asc
        };
        let nulls = match (nulls_first, descending) {
            (Some(true), _) => NullsOrder::First,
            (Some(false), _) => NullsOrder::Last,
            (None, true) => NullsOrder::First,
            (None, false) => NullsOrder::Last,
        };
        out.push(OrderBy {
            target: OrderByTarget::Column(column),
            direction,
            nulls,
        });
    }
    Ok(out)
}
