#!/usr/bin/env python3
"""Converte os vetores do ML-DSA-65 para o formato compacto dos testes
(o mesmo de wycheproof.py: linhas `G seção` e `T id resultado campo...`,
com `-` para vazio).

Para caber no repositório, chaves e assinaturas que o teste só compara viram
SHA3-256 (`H(...)`), e dos grupos de casos quase iguais do Wycheproof entra
uma amostra. Com `tudo` no fim, sai o conjunto inteiro (campanha local).

Uso: mldsa.py acvp ML-DSA-keyGen-FIPS204.json ML-DSA-sigGen-FIPS204.json ML-DSA-sigVer-FIPS204.json [tudo]
     mldsa.py wycheproof mldsa_65_verify_test.json mldsa_65_sign_seed_test.json [tudo]
As entradas vêm de usnistgov/ACVP-Server (gen-val/json-files, arquivos
internalProjection.json) e de C2SP/wycheproof (testvectors_v1).

Seções:
  keygen   semente H(pk) H(sk)
  sigver   contexto mensagem assinatura        (interface externa, pura)
  sigvermu mu assinatura                       (mu de fora)
  sigverm  M' assinatura                       (interface interna)
  siggen   sk contexto mensagem rnd H(assinatura)
  semente  semente H(pk) contexto mensagem rnd H(assinatura)
Nas de verificação, a chave pública vem na linha do grupo.
"""
import hashlib
import json
import sys

ZERO = "00" * 32


def h(x):
    return hashlib.sha3_256(bytes.fromhex(x)).hexdigest()


def linha(t, res, *campos):
    print(" ".join(["T", str(t["tcId"]), res] + [c or "-" for c in campos]))


def grupos(arq, **filtro):
    todos = json.load(open(arq))["testGroups"]
    return [g for g in todos if all(g.get(k) == v for k, v in filtro.items())]


def acvp(keygen, siggen, sigver, tudo):
    p = {"parameterSet": "ML-DSA-65"}
    puro = dict(p, signatureInterface="external", preHash="pure")
    interno = dict(p, signatureInterface="internal")
    print("# ML-DSA-65, ACVP-Server (FIPS 204): keyGen, sigGen e sigVer")
    print("G keygen")
    for g in grupos(keygen, **p):
        for t in g["tests"]:
            linha(t, "v", t["seed"], h(t["pk"]), h(t["sk"]))
    print("G siggen")
    for g in grupos(siggen, **puro):
        for t in g["tests"][: None if tudo else 5]:
            linha(t, "v", t["sk"], t["context"], t["message"], t.get("rnd", ZERO), h(t["signature"]))
    res = lambda t: "v" if t["testPassed"] else "i"
    for g in grupos(sigver, **puro):
        for t in g["tests"]:
            print("G sigver", t["pk"])
            linha(t, res(t), t["context"], t["message"], t["signature"])
    for g in grupos(sigver, externalMu=True, **interno):
        for t in g["tests"]:
            print("G sigvermu", t["pk"])
            linha(t, res(t), t["mu"], t["signature"])
    if tudo:
        for g in grupos(sigver, externalMu=False, **interno):
            for t in g["tests"]:
                print("G sigverm", t["pk"])
                linha(t, res(t), t["message"], t["signature"])


def na_amostra(t, vistos):
    """Dois casos de norma por polinômio de z, e o primeiro e o último dos 48
    que trocam um byte de c~; o resto entra inteiro."""
    c = t["comment"]
    if c.startswith("violate index"):
        chave = int(c.split()[2]) // 256
        vistos[chave] = vistos.get(chave, 0) + 1
        return vistos[chave] <= 2
    if "-th byte of c_tilde" in c:
        return " 0-th" in c or " 47-th" in c
    return True


def wycheproof(verify, seed, tudo):
    print("# ML-DSA-65, Wycheproof: mldsa_65_sign_seed_test e mldsa_65_verify_test")
    print("G semente")
    feitas = set()
    for g in grupos(seed):
        for t in g["tests"]:
            # Fora: semente de tamanho errado (o tipo não deixa) e casos só com mu.
            if len(g["privateSeed"]) != 64 or "msg" not in t:
                continue
            res = t["result"][0]
            if res == "v":
                feitas.add(t["sig"])
            linha(t, res, g["privateSeed"], h(g["publicKey"]), t.get("ctx"), t["msg"], t.get("rnd", ZERO), h(t["sig"]))
    # Os válidos já conferidos pela seção `semente` não se repetem.
    vistos = {}
    for g in grupos(verify):
        casos = [t for t in g["tests"] if t["sig"] not in feitas and (tudo or na_amostra(t, vistos))]
        if casos:
            print("G sigver", g["publicKey"])
        for t in casos:
            linha(t, t["result"][0], t.get("ctx"), t["msg"], t["sig"])


tudo = sys.argv[-1] == "tudo"
{"acvp": acvp, "wycheproof": wycheproof}[sys.argv[1]](*[a for a in sys.argv[2:] if a != "tudo"], tudo)
