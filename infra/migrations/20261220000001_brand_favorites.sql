-- Following a brand is independent of saving a particular benefit or
-- asking for notifications. Both endpoints derive the owner from auth.
CREATE TABLE user_brand_favorites (
    user_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    brand_id uuid NOT NULL REFERENCES brands(id) ON DELETE CASCADE,
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, brand_id)
);
CREATE INDEX user_brand_favorites_brand_idx ON user_brand_favorites (brand_id);
ALTER TABLE user_brand_favorites ENABLE ROW LEVEL SECURITY;
ALTER TABLE user_brand_favorites FORCE ROW LEVEL SECURITY;
REVOKE ALL ON user_brand_favorites FROM PUBLIC;
DO $$
BEGIN
    IF EXISTS (SELECT FROM pg_roles WHERE rolname = 'anon') THEN
        REVOKE ALL ON user_brand_favorites FROM anon;
    END IF;
    IF EXISTS (SELECT FROM pg_roles WHERE rolname = 'authenticated') THEN
        REVOKE ALL ON user_brand_favorites FROM authenticated;
    END IF;
END $$;

-- The existing event allowlist reserves both names. Only a real change
-- produces an event. As with bookmarks, analytics cannot fail a user action.
CREATE FUNCTION record_brand_favorite() RETURNS trigger
LANGUAGE plpgsql SET search_path = pg_catalog, public AS $$
DECLARE
    v uuid;
    owner_id uuid := CASE WHEN TG_OP = 'INSERT' THEN NEW.user_id ELSE OLD.user_id END;
    brand uuid := CASE WHEN TG_OP = 'INSERT' THEN NEW.brand_id ELSE OLD.brand_id END;
BEGIN
    IF now() < COALESCE(NULLIF(current_setting('mazimi.behavior_events_from', true), '')::timestamptz,
                       '2026-12-12 15:00:00+00'::timestamptz)
       OR NOT EXISTS (SELECT FROM users WHERE id = owner_id)
       OR NOT EXISTS (SELECT FROM brands WHERE id = brand) THEN
        RETURN NULL;
    END IF;
    v := behavior_pseudo_id(owner_id);
    IF v IS NOT NULL THEN
        INSERT INTO behavior_events (event_id, pseudo_id, event_type, brand_id, occurred_at)
        VALUES (gen_random_uuid(), v,
                CASE WHEN TG_OP='INSERT' THEN 'brand_favorite' ELSE 'brand_unfavorite' END,
                brand, now());
    END IF;
    RETURN NULL;
EXCEPTION WHEN OTHERS THEN
    RAISE WARNING 'brand event not recorded: %', SQLSTATE;
    RETURN NULL;
END $$;
REVOKE ALL ON FUNCTION record_brand_favorite() FROM PUBLIC;
CREATE TRIGGER brand_favorite_changed AFTER INSERT OR DELETE ON user_brand_favorites
FOR EACH ROW EXECUTE FUNCTION record_brand_favorite();
