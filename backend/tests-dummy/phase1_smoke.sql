-- Smoke test Modul 10 Fase 1 (migrasi 0002) — nilai DUMMY saja.
-- Pakai: psql "$DATABASE_URL" -v ON_ERROR_STOP=1 -f phase1_smoke.sql
-- Harapan: semua baris NOTICE diawali PASS; tidak ada FAIL/ERROR.
-- Idempotent: membersihkan sisa dummy dari run sebelumnya di awal.
\pset pager off

SELECT 'tabel total (harapan 17): ' || count(*) FROM information_schema.tables
  WHERE table_schema = 'public' AND table_type = 'BASE TABLE';
SELECT 'kolom conversations.upstream_cookie_id ada: ' ||
  EXISTS (SELECT 1 FROM information_schema.columns
    WHERE table_name='conversations' AND column_name='upstream_cookie_id');
SELECT 'enum cookie_status ada: ' ||
  EXISTS (SELECT 1 FROM pg_type WHERE typname='cookie_status');

DO $$
DECLARE
  c1 UUID; c2 UUID; u1 UUID; conv1 UUID;
  ok BOOLEAN;
BEGIN
  -- Bersihkan sisa dummy run sebelumnya.
  DELETE FROM conversations WHERE user_id IN
    (SELECT id FROM users WHERE email = 'dummy-phase1@example.invalid');
  DELETE FROM users WHERE email = 'dummy-phase1@example.invalid';
  DELETE FROM upstream_cookies WHERE label IN ('Dummy 1', 'Dummy tamu');

  -- Cookie dummy 1 (bytea dummy, BUKAN header asli) + cookie tamu + user dummy.
  -- expires_at diisi eksplisit seperti yang dilakukan aplikasi
  -- (models::create_cookie: now() + 2 hari) — DDL tidak punya DEFAULT
  -- untuk kolom ini (sesuai §3 desain).
  INSERT INTO upstream_cookies (label, cookie_header_encrypted, cookie_header_nonce, cookie_names, expires_at)
  VALUES ('Dummy 1', '\x0102030405060708090a0b0c0d0e0f10'::bytea,
          '\x0102030405060708090a0b0c'::bytea, ARRAY['hatch_sess','hatch_vml'],
          now() + interval '2 days')
  RETURNING id INTO c1;
  INSERT INTO upstream_cookies (label, is_guest, cookie_header_encrypted, cookie_header_nonce, cookie_names, expires_at)
  VALUES ('Dummy tamu', true, '\x0202'::bytea, '\x0202030405060708090a0b0c'::bytea, ARRAY['hatch_sess'],
          now() + interval '2 days')
  RETURNING id INTO c2;
  INSERT INTO users (email, role) VALUES ('dummy-phase1@example.invalid', 'vip')
  RETURNING id INTO u1;

  SELECT (status = 'active' AND NOT is_guest AND use_count = 0
    AND expires_at > now() + interval '47 hours'
    AND expires_at < now() + interval '49 hours')
    INTO ok FROM upstream_cookies WHERE id = c1;
  IF ok THEN RAISE NOTICE 'PASS: default status active, is_guest false, use_count 0, expires ~+2 hari';
  ELSE RAISE EXCEPTION 'FAIL: default cookie tidak sesuai'; END IF;

  SELECT is_guest INTO ok FROM upstream_cookies WHERE id = c2;
  IF ok THEN RAISE NOTICE 'PASS: cookie tamu is_guest true';
  ELSE RAISE EXCEPTION 'FAIL: is_guest tamu false'; END IF;

  -- Assignment slot 1 OK; slot 0/6 ditolak; slot duplikat ditolak.
  INSERT INTO user_cookie_assignments (user_id, cookie_id, slot) VALUES (u1, c1, 1);
  BEGIN
    INSERT INTO user_cookie_assignments (user_id, cookie_id, slot) VALUES (u1, c1, 0);
    RAISE EXCEPTION 'FAIL: slot 0 lolos';
  EXCEPTION WHEN check_violation THEN RAISE NOTICE 'PASS: slot 0 ditolak (CHECK)';
  END;
  BEGIN
    INSERT INTO user_cookie_assignments (user_id, cookie_id, slot) VALUES (u1, c1, 6);
    RAISE EXCEPTION 'FAIL: slot 6 lolos';
  EXCEPTION WHEN check_violation THEN RAISE NOTICE 'PASS: slot 6 ditolak (CHECK)';
  END;
  BEGIN
    INSERT INTO user_cookie_assignments (user_id, cookie_id, slot) VALUES (u1, c2, 1);
    RAISE EXCEPTION 'FAIL: slot duplikat lolos';
  EXCEPTION WHEN unique_violation THEN RAISE NOTICE 'PASS: slot duplikat ditolak (UNIQUE)';
  END;

  -- Hapus cookie yang masih dirujuk assignment -> RESTRICT (gagal).
  BEGIN
    DELETE FROM upstream_cookies WHERE id = c1;
    RAISE EXCEPTION 'FAIL: hapus cookie ber-assignment lolos';
  EXCEPTION WHEN foreign_key_violation THEN RAISE NOTICE 'PASS: hapus cookie ber-assignment ditolak (RESTRICT)';
  END;

  -- Pin conversation ke cookie; setelah assignment dilepas + cookie
  -- dihapus, pin harus SET NULL (conversation tetap kebaca).
  INSERT INTO conversations (user_id, model_slug, upstream_cookie_id)
  VALUES (u1, 'muse-spark', c1) RETURNING id INTO conv1;
  SELECT (upstream_cookie_id = c1) INTO ok FROM conversations WHERE id = conv1;
  IF ok THEN RAISE NOTICE 'PASS: pin conversation tersimpan';
  ELSE RAISE EXCEPTION 'FAIL: pin conversation tidak tersimpan'; END IF;
  DELETE FROM user_cookie_assignments WHERE user_id = u1;
  DELETE FROM upstream_cookies WHERE id = c1;
  SELECT (upstream_cookie_id IS NULL) INTO ok FROM conversations WHERE id = conv1;
  IF ok THEN RAISE NOTICE 'PASS: pin jadi NULL setelah cookie dihapus (ON DELETE SET NULL)';
  ELSE RAISE EXCEPTION 'FAIL: pin tidak jadi NULL'; END IF;

  -- Hapus user -> assignment ikut terhapus (CASCADE).
  INSERT INTO user_cookie_assignments (user_id, cookie_id, slot) VALUES (u1, c2, 2);
  DELETE FROM users WHERE id = u1;
  SELECT NOT EXISTS (SELECT 1 FROM user_cookie_assignments WHERE user_id = u1) INTO ok;
  IF ok THEN RAISE NOTICE 'PASS: assignment ikut terhapus saat user dihapus (CASCADE)';
  ELSE RAISE EXCEPTION 'FAIL: assignment tidak ikut terhapus'; END IF;

  -- Bersihkan sisa dummy.
  DELETE FROM conversations WHERE id = conv1;
  DELETE FROM upstream_cookies WHERE id = c2;
  SELECT ((SELECT count(*) FROM upstream_cookies WHERE label IN ('Dummy 1','Dummy tamu')) = 0
    AND (SELECT count(*) FROM user_cookie_assignments) = 0) INTO ok;
  IF ok THEN RAISE NOTICE 'PASS: tabel bersih setelah smoke test';
  ELSE RAISE EXCEPTION 'FAIL: sisa dummy tertinggal'; END IF;
END $$;
