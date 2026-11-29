-- Why the person asked for a call that needs approval, as their client sent
-- it (spec 017, ADR api-surfaces/031). A client that can ask its user a
-- question asks it before the request is kept; the answer is shown to
-- whoever decides, as data. Null when the client could not ask or the person
-- gave none.
alter table donat.approval_request
    add column if not exists reason text
        check (reason is null or (reason <> '' and char_length(reason) <= 500));
