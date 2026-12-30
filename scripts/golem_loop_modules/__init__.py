"""Internal modules for the Simulacra persistent host loop (golem_loop.py)."""


def tables_present(connection, *names) -> bool:
    """True when every named table or index exists — a cheap schema fast path.

    One sqlite_master probe replaces re-running idempotent CREATE statements
    (and executescript's implicit commit) on every turn. Correctness is
    always derived from the live database state, never from a cache.
    """
    placeholders = ",".join("?" for _ in names)
    row = connection.execute(
        f"SELECT count(*) FROM sqlite_master WHERE name IN ({placeholders})", names
    ).fetchone()
    return bool(row and row[0] == len(names))
