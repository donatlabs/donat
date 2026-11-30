-- A support ticket carries a free-text note a person wrote and a copy of it
-- with the personal data taken out. The note may hold a name, a phone number,
-- an email address; the redacted copy is what an AI agent is allowed to read.
CREATE TABLE public.support_ticket (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    subject text NOT NULL CHECK (length(subject) BETWEEN 1 AND 200),
    note text NOT NULL CHECK (length(note) BETWEEN 1 AND 4000),
    -- Which version of the note the redaction belongs to. A new note gets a
    -- new revision, so a redaction of the old text can never overwrite the
    -- copy of the new one.
    note_revision uuid NOT NULL DEFAULT gen_random_uuid(),
    note_redacted text,
    created_by text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);

-- Mechanical bookkeeping, nothing a declaration could say instead: every
-- change of the note stamps a fresh revision and drops the copy made from
-- the old text, the way an updated_at column is stamped. The copy of the new
-- text is written by the redaction process, never here.
CREATE FUNCTION public.support_ticket_note_revision() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'INSERT' OR NEW.note IS DISTINCT FROM OLD.note THEN
        NEW.note_revision := gen_random_uuid();
        NEW.note_redacted := NULL;
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER support_ticket_note_revision
    BEFORE INSERT OR UPDATE OF note ON public.support_ticket
    FOR EACH ROW EXECUTE FUNCTION public.support_ticket_note_revision();
