SELECT current_setting('transaction_read_only') = 'off',
       (SELECT bool_and(has_table_privilege('kelson_message.' || t, p))
        FROM unnest(ARRAY['journal', 'groups', 'subscriptions', 'messages', 'deliveries',
                          'failures', 'submissions']) t,
             unnest(ARRAY['SELECT', 'INSERT', 'UPDATE', 'DELETE']) p),
       (SELECT bool_and(has_function_privilege(f, 'EXECUTE'))
        FROM unnest(ARRAY['pg_advisory_xact_lock(int,int)', 'pg_advisory_xact_lock_shared(int,int)',
                          'pg_try_advisory_xact_lock(int,int)', 'pg_current_xact_id_if_assigned()',
                          'pg_is_in_recovery()', 'pg_xact_status(xid8)']) f)
