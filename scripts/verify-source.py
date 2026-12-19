"""Offline structural checks, not a Rust/Slint compiler or integration test."""
from pathlib import Path
import re, sqlite3, struct, tomllib
root=Path(__file__).resolve().parent.parent
cargo=tomllib.loads((root/'Cargo.toml').read_text())
assert cargo['package']['version']=='1.0.0'
for p in ['src/lib.rs','src/main.rs','ui/main.slint','build.rs','README.md','AGENTS.md','installer/PhotoSortAI.iss','.github/workflows/windows.yml']:
    assert (root/p).is_file(),p
for mod in re.findall(r'pub mod (\w+);',(root/'src/lib.rs').read_text()):
    assert (root/'src'/f'{mod}.rs').is_file(),mod
print('PASS: Cargo TOML, version, required files and modules')
ui=(root/'ui/main.slint').read_text(); main=(root/'src/main.rs').read_text()
callbacks={x.replace('-','_') for x in re.findall(r'callback ([\w-]+)\(',ui)}
handlers=set(re.findall(r'cb!\(on_([\w]+),',main))
assert callbacks==handlers,(callbacks-handlers,handlers-callbacks)
props={x.replace('-','_') for x in re.findall(r'property <[^>]+> ([\w-]+)',ui)}
for name in re.findall(r'\b(?:ui|u)\.(?:get|set)_([\w]+)\(',main):
    if name in {'title','description','level'}:continue
    assert name in props,name
print(f'PASS: {len(callbacks)} GUI callback names and property bindings')
cat=(root/'src/catalog.rs').read_text(); ops=(root/'src/operations.rs').read_text()
schema=re.search(r'execute_batch\("(.*?)"\)',cat,re.S).group(1)
c=sqlite3.connect(':memory:');c.executescript(schema)
queries=[]
for source in [cat,ops,(root/'src/people.rs').read_text()]:
    for sql in re.findall(r'"((?:SELECT|INSERT|UPDATE|DELETE) [^"\n]+)"',source):
        n=max([int(x) for x in re.findall(r'\?(\d+)',sql)]+[0]);c.execute('EXPLAIN '+sql,[None]*n);queries.append(sql)
arc=(root/'src/archive.rs').read_text()
a=sqlite3.connect(':memory:')
a.executescript(re.search(r'execute_batch\("(CREATE TABLE archive_entries.*?)"\)',arc,re.S).group(1))
for sql in re.findall(r'"((?:SELECT|INSERT|UPDATE|DELETE) [^"\n]+)"',arc):
    n=max([int(x) for x in re.findall(r'\?(\d+)',sql)]+[0])
    (c if ' FROM operations ' in sql else a).execute('EXPLAIN '+sql,[None]*n);queries.append(sql)
print(f'PASS: SQLite schemas and {len(queries)} SQL statement preparations')
c.execute("INSERT INTO batches(created,mode,status) VALUES('now','copy','done')")
c.execute("INSERT INTO operations(batch_id,src,dst,hash,mode,state) VALUES(1,'src','dst','hash','copy','done')")
assert c.execute("SELECT max(batch_id) FROM operations WHERE state IN ('done','copied','pending')").fetchone()==(1,)
c.execute("UPDATE operations SET state='undone' WHERE id=1")
assert c.execute("SELECT max(batch_id) FROM operations WHERE state IN ('done','copied','pending')").fetchone()==(None,)
print('PASS: SQLite reversible-batch selection on sample rows')
icon=(root/'assets/app.ico').read_bytes();reserved,typ,n=struct.unpack_from('<HHH',icon);assert (reserved,typ)==(0,1) and n>=5
for i in range(n):
    w,h,_,_,_,_,size,offset=struct.unpack_from('<BBBBHHII',icon,6+16*i);assert offset+size<=len(icon)
print(f'PASS: ICO header and {n} image entries')
rows=[l.split(';') for l in (root/'assets/cities.csv').read_text().splitlines() if l and not l.startswith('#')]
assert all(len(r)==5 and abs(float(r[2]))<=90 and abs(float(r[3]))<=180 and 0<float(r[4])<=100 for r in rows)
print(f'PASS: {len(rows)} bundled city rows')
model_hashes=re.findall(r'Some\("([a-f0-9]{64})"\)',(root/'src/ai.rs').read_text());assert len(model_hashes)==2
for h in model_hashes:assert h in (root/'scripts/download-models.ps1').read_text() and h in (root/'README.md').read_text()
face_hashes=re.findall(r'Some\("([a-f0-9]{64})"\)',(root/'src/faces.rs').read_text());assert len(face_hashes)==2
for h in face_hashes:assert h in (root/'scripts/download-models.ps1').read_text() and h in (root/'README.md').read_text()
png=(root/'assets/world-map.png').read_bytes();assert png[:8]==b'\x89PNG\r\n\x1a\n'
assert struct.unpack_from('>II',png,16)==(4096,2048)
detail=(root/'assets/world-detail.png').read_bytes()
assert detail[:8]==b'\x89PNG\r\n\x1a\n' and struct.unpack_from('>II',detail,16)==(8192,4096)
places=[l.split(';') for l in (root/'assets/map-places.csv').read_text().splitlines() if l and not l.startswith('#')]
assert len(places)>5000 and all(len(r)==5 and abs(float(r[2]))<=90 and abs(float(r[3]))<=180 for r in places)
assert 'https://' not in (root/'src/map.rs').read_text()
print('PASS: CLIP/face checksum consistency and embedded offline map')
try:
    import yaml
except ImportError:
    print('SKIP: PyYAML not installed')
else:
    y=yaml.safe_load((root/'.github/workflows/windows.yml').read_text());assert 'jobs' in y and 'windows' in y['jobs'];print('PASS: workflow YAML syntax')
print('Structural checks complete; Rust, Slint, ONNX and Windows execution are not tested here.')
