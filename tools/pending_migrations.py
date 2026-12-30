import sqlite3
import sys

db, want = sys.argv[1], [int(v) for v in sys.argv[2:]]
c = sqlite3.connect("file:%s?mode=ro" % db, uri=True)
have = {r[0] for r in c.execute("select version from schema_migrations")}
print(" ".join(str(v) for v in sorted(set(want) - have)))
