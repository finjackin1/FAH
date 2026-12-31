"""License texts of every Rust library inside FAH.exe -> dados/licencas/bibliotecas.txt. Run after changing Cargo.lock: python ferramentas/licencas.py"""
import json
import subprocess
from pathlib import Path

RAIZ = Path(__file__).resolve().parent.parent
d = json.loads(subprocess.run(["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", "x86_64-pc-windows-msvc"], cwd=RAIZ, check=True, capture_output=True).stdout)
nos, pacotes = {n["id"]: n for n in d["resolve"]["nodes"]}, {p["id"]: p for p in d["packages"]}
usados, fila = set(), [d["resolve"]["root"]]
while fila:
    i = fila.pop()
    if i not in usados:
        usados.add(i)
        fila += [e["pkg"] for e in nos[i]["deps"] if any(k["kind"] is None for k in e["dep_kinds"])]
usados.discard(d["resolve"]["root"])
lista, textos = [], {}
for p in sorted((pacotes[i] for i in usados), key=lambda p: (p["name"], p["version"])):
    nome = f"{p['name']} {p['version']}"
    lista.append(f"{nome} | {p['license'] or 'ver o texto'} | {p['repository'] or ''}")
    for a in sorted(Path(p["manifest_path"]).parent.rglob("*")):
        if a.is_file() and a.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "NOTICE", "UNLICENSE")) and a.suffix.lower() in ("", ".txt", ".md") or a.is_file() and a.parent.name == "LICENSES":
            t = "\n".join(x.rstrip() for x in a.read_text("utf-8", "replace").strip().splitlines())
            textos.setdefault(t, []).append(nome)
s = "Bibliotecas Rust dentro do FAH.exe\n\n" + "\n".join(lista) + "\n"
for t, quem in textos.items():
    s += "\n" + "=" * 80 + "\n" + ", ".join(dict.fromkeys(quem)) + "\n" + "-" * 80 + "\n" + t + "\n"
(RAIZ / "dados/licencas/bibliotecas.txt").write_text(s, "utf-8", newline="\n")
print(len(lista), "bibliotecas,", len(textos), "textos")
