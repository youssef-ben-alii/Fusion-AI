"""Plays back script.json: {"role" or "role:task title": [reply, reply, ...]}. The last reply repeats."""
import json
import os
import re
import sys
import time
from pathlib import Path

box, role = Path(sys.argv[1]), sys.argv[2]
prompt = sys.stdin.read()
m = re.search(r"^Task: (.+)$", prompt, re.M)
script = json.loads((box / "script.json").read_text())
key = f"{role}:{m[1]}" if m and f"{role}:{m[1]}" in script else role
count = box / (re.sub(r"\W", "_", key) + ".count")
n = int(count.read_text()) if count.exists() else 0
count.write_text(str(n + 1))
(box / f"{re.sub(r'\W', '_', key)}.{n}.prompt").write_text(prompt)
(box / "temps").open("a").write(f"{os.environ['TEMP']}|{os.path.isdir(os.environ['TEMP'])}\n")
r = script[key][min(n, len(script[key]) - 1)]
if r.get("together"):  # wait until that many agents work at the same time
    (box / f"{os.getpid()}.here").touch()
    end = time.time() + 40
    while len(list(box.glob("*.here"))) < r["together"] and time.time() < end:
        time.sleep(0.05)
time.sleep(r.get("sleep", 0))
if r.get("crash"):
    sys.exit(r["crash"])
for path, text in r.get("write", {}).items():
    Path(path).parent.mkdir(parents=True, exist_ok=True)
    Path(path).write_text(text)
print(json.dumps(r["answer"]))
