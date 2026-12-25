#!/usr/bin/env python3
"""Zonas assinadas de teste do validador DNSSEC (T-854; ADR 0090, item 8).

Faz o papel de um servidor com autoridade sobre a árvore de teste e grava em
`zonas.bin` a resposta de cada pergunta (mensagem DNS com o tamanho na
frente). Os casos de recusa são respostas adulteradas de propósito. As chaves
privadas são fixas e públicas: não protegem nada. Precisa do pacote
`cryptography`. Uso: `python3 gerar.py` (imprime o resumo da âncora).
"""

import base64
import hashlib
import pathlib
import struct

from cryptography.hazmat.primitives import hashes
from cryptography.hazmat.primitives.asymmetric import ec
from cryptography.hazmat.primitives.asymmetric.utils import decode_dss_signature

A, NS, CNAME, SOA, TXT, DNAME, DS, RRSIG, NSEC, DNSKEY, NSEC3 = 1, 2, 5, 6, 16, 39, 43, 46, 47, 48, 50
INCEPTION, EXPIRATION = 1_767_225_600, 2_840_140_800  # 2026-01-01 a 2060-01-01
EXPIRED = 1_769_904_000  # 2026-02-01
TTL = 3600
ECDSA = 13


def wire(name):
    out = b""
    for label in name.rstrip(".").split("."):
        if label:
            out += bytes([len(label)]) + label.lower().encode()
    return out + b"\0"


def labels(name):
    return [x for x in name.rstrip(".").split(".") if x]


def parent(name):
    return ".".join(labels(name)[1:]) or "."


def join(label, name):
    return label if name == "." else f"{label}.{name}"


def under(name, zone):
    return zone == "." or name == zone or name.endswith("." + zone)


def canon(name):
    return [x.encode() for x in reversed(labels(name))]


def key_tag(rdata):
    ac = sum(b << 8 if i % 2 == 0 else b for i, b in enumerate(rdata))
    return (ac + (ac >> 16)) & 0xFFFF


def bitmap(types):
    out = b""
    for window in sorted({t >> 8 for t in types}):
        bits = bytearray(32)
        for t in types:
            if t >> 8 == window:
                bits[(t & 255) // 8] |= 0x80 >> (t % 8)
        bits = bytes(bits).rstrip(b"\0")
        out += bytes([window, len(bits)]) + bits
    return out


def rr(name, rtype, rdata, ttl=TTL):
    return wire(name) + struct.pack(">HHIH", rtype, 1, ttl, len(rdata)) + rdata


class Zone:
    def __init__(self, name, seed, nsec3=None, signed=True, alg=ECDSA):
        self.name, self.nsec3, self.signed, self.alg = name, nsec3, signed, alg
        scalar = int.from_bytes(hashlib.sha256(seed.encode()).digest(), "big") >> 1
        self.key = ec.derive_private_key(scalar, ec.SECP256R1())
        n = self.key.public_key().public_numbers()
        self.dnskey = struct.pack(">HBB", 257, 3, alg) + n.x.to_bytes(32, "big") + n.y.to_bytes(32, "big")
        self.records = {(name, SOA): [wire(name) + wire(name) + struct.pack(">IIIII", 1, 2, 3, 4, 60)]}
        if signed:
            self.records[(name, DNSKEY)] = [self.dnskey]

    def add(self, name, rtype, rdata):
        self.records.setdefault((name, rtype), []).append(rdata)

    def ds(self):
        digest = hashlib.sha256(wire(self.name) + self.dnskey).digest()
        return struct.pack(">HBB", key_tag(self.dnskey), self.alg, 2) + digest

    def sign(self, owner, rtype, rdatas, expiration=EXPIRATION):
        """O RRSIG do conjunto; o dono com `*` assina o curinga."""
        count = len([x for x in labels(owner) if x != "*"])
        head = struct.pack(
            ">HBBIIIH", rtype, ECDSA, count, TTL, expiration, INCEPTION, key_tag(self.dnskey)
        ) + wire(self.name)
        data = head
        for rdata in sorted(set(rdatas)):
            data += wire(owner) + struct.pack(">HHIH", rtype, 1, TTL, len(rdata)) + rdata
        r, s = decode_dss_signature(self.key.sign(data, ec.ECDSA(hashes.SHA256())))
        return head + r.to_bytes(32, "big") + s.to_bytes(32, "big")

    def rrset(self, owner, rtype, rdatas=None, as_name=None, expiration=EXPIRATION):
        rdatas = self.records[(owner, rtype)] if rdatas is None else rdatas
        shown = as_name or owner
        out = [rr(shown, rtype, d) for d in rdatas]
        if self.signed:
            out.append(rr(shown, RRSIG, self.sign(owner, rtype, rdatas, expiration)))
        return out

    def names(self):
        return sorted({n for n, _ in self.records}, key=canon)

    def types(self, name):
        t = {t for n, t in self.records if n == name}
        return t | ({RRSIG} if self.signed else set())

    # NSEC
    def nsec(self, name):
        """O NSEC do nome, ou o que o cobre."""
        names = self.names()
        before = [n for n in names if canon(n) <= canon(name)]
        owner = before[-1]
        nxt = names[(names.index(owner) + 1) % len(names)]
        rdata = wire(nxt) + bitmap(self.types(owner) | {NSEC})
        return self.rrset(owner, NSEC, [rdata])

    # NSEC3
    def hash3(self, name):
        salt, iterations, _ = self.nsec3
        h = hashlib.sha1(wire(name) + salt).digest()
        for _ in range(iterations):
            h = hashlib.sha1(h + salt).digest()
        return h

    def chain3(self):
        names = set(self.names())
        if self.nsec3[2]:  # `opt-out`: delegação sem `DS` fica fora da cadeia
            names = {n for n in names if not (self.types(n) == {NS, RRSIG} and n != self.name)}
        for n in list(names):
            while n != self.name:
                n = parent(n)
                names.add(n)
        return sorted((self.hash3(n), n) for n in names)

    def nsec3_record(self, i):
        salt, iterations, opt_out = self.nsec3
        chain = self.chain3()
        h, name = chain[i]
        owner = join(base64.b32hexencode(h).decode().lower(), self.name)
        types = self.types(name)
        if types == {RRSIG} or types == {NS, RRSIG}:
            types = types - {RRSIG}
        rdata = struct.pack(">BBHB", 1, int(opt_out), iterations, len(salt)) + salt
        rdata += b"\x14" + chain[(i + 1) % len(chain)][0] + bitmap(types)
        return self.rrset(owner, NSEC3, [rdata])

    def match3(self, name):
        return self.nsec3_record([n for _, n in self.chain3()].index(name))

    def cover3(self, name):
        h, chain = self.hash3(name), self.chain3()
        before = [i for i, (x, _) in enumerate(chain) if x < h]
        return self.nsec3_record(before[-1] if before else len(chain) - 1)

    def exists(self, name):
        return any(under(n, name) for n in self.names())

    def answer(self, qname, qtype):
        """(rcode, resposta, autoridade) de uma pergunta à zona."""
        if (qname, qtype) in self.records:
            return 0, self.rrset(qname, qtype), []
        if (qname, CNAME) in self.records:
            return 0, self.rrset(qname, CNAME), []
        soa = self.rrset(self.name, SOA)
        if not self.signed:
            return (0 if self.exists(qname) else 3), [], soa
        if self.exists(qname):
            if not self.nsec3:
                return 0, [], soa + self.nsec(qname)
            if qname in [n for _, n in self.chain3()]:
                return 0, [], soa + self.match3(qname)
            return 0, [], soa + self.match3(parent(qname)) + self.cover3(qname)
        encloser = parent(qname)
        while not self.exists(encloser):
            encloser = parent(encloser)
        star = join("*", encloser)
        next_closer = ".".join(labels(qname)[-(len(labels(encloser)) + 1):])
        if (star, qtype) in self.records:
            proof = self.cover3(next_closer) if self.nsec3 else self.nsec(qname)
            return 0, self.rrset(star, qtype, as_name=qname), proof
        if self.nsec3:
            proof = self.match3(encloser) + self.cover3(next_closer) + self.cover3(star)
        else:
            proof = self.nsec(qname) + self.nsec(star)
        return 3, [], soa + list(dict.fromkeys(proof))


def address(last):
    return bytes([10, 0, 2, last])


root = Zone(".", "raiz")
test = Zone("test", "test")
optimus = Zone("optimus.test", "optimus")
tres = Zone("tres.test", "tres", nsec3=(b"\xab\xcd", 5, False))
aberta = Zone("aberta.test", "aberta", nsec3=(b"", 0, True))
lenta = Zone("lenta.test", "lenta", nsec3=(b"", 500, False))
livre = Zone("livre.test", "livre", signed=False)
filha = Zone("filha.aberta.test", "filha", signed=False)
roubada = Zone("roubada.test", "roubada")
trocada = Zone("trocada.test", "trocada")
novo = Zone("novo.test", "novo", alg=253)
zones = [root, test, optimus, tres, aberta, lenta, livre, roubada, trocada, novo, filha]

for child in zones[1:]:
    up = root if child is test else aberta if child is filha else test
    up.add(child.name, NS, wire("ns.test"))
    if child is trocada:
        up.add(child.name, DS, Zone("trocada.test", "outra-chave").ds())
    elif child.signed:
        up.add(child.name, DS, child.ds())

optimus.add("eco.optimus.test", A, address(2))
optimus.add("apelido.optimus.test", CNAME, wire("eco.optimus.test"))
optimus.add("fora.optimus.test", CNAME, wire("a.livre.test"))
optimus.add("velho.optimus.test", DNAME, wire("tres.test"))
optimus.add("*.curinga.optimus.test", A, address(7))
optimus.add("real.curinga.optimus.test", A, address(8))
optimus.add("texto.optimus.test", TXT, b"\x02oi")
optimus.add("a.vazio.optimus.test", A, address(9))
for name in ["adulterada", "vencida", "semassinatura", "negada", "semdados", "dois"]:
    optimus.add(f"{name}.optimus.test", A, address(2))
optimus.add("dois.optimus.test", A, address(3))
tres.add("eco.tres.test", A, address(2))
tres.add("*.curinga.tres.test", A, address(7))
tres.add("negada.tres.test", A, address(2))
aberta.add("eco.aberta.test", A, address(2))
lenta.add("eco.lenta.test", A, address(2))
livre.add("a.livre.test", A, address(2))
filha.add("a.filha.aberta.test", A, address(2))
for z in [roubada, trocada, novo]:
    z.add("a." + z.name, A, address(2))


def zone_of(qname, qtype):
    found = [z for z in zones if under(qname, z.name) and not (qtype == DS and z.name == qname != ".")]
    return max(found, key=lambda z: len(labels(z.name)))


def respond(qname, qtype):
    zone = zone_of(qname, qtype)
    # `velho` é um DNAME: o que está abaixo dele vira um CNAME sem assinatura.
    if under(qname, "velho.optimus.test") and qname != "velho.optimus.test":
        target = qname.replace("velho.optimus.test", "tres.test")
        rcode, answer, authority = respond(target, qtype)
        dname = optimus.rrset("velho.optimus.test", DNAME)
        return rcode, dname + [rr(qname, CNAME, wire(target))] + answer, authority
    rcode, answer, authority = zone.answer(qname, qtype)
    if (qname, CNAME) in zone.records and qtype != CNAME:
        target = next(t for t in TARGETS if wire(t) == zone.records[(qname, CNAME)][0])
        rcode, more, authority = respond(target, qtype)
        answer = answer + more

    # Os casos que o validador tem de recusar.
    if qname == "adulterada.optimus.test" and qtype == A:
        answer = [rr(qname, A, address(66)), answer[1]]
    if qname == "vencida.optimus.test" and qtype == A:
        answer = optimus.rrset(qname, A, expiration=EXPIRED)
    if qname == "semassinatura.optimus.test" and qtype == A:
        answer = answer[:1]
    if qname == "negada.optimus.test" and qtype == A:
        rcode, answer = 3, []
        authority = optimus.nsec("a.vazio.optimus.test") + optimus.nsec("zz.optimus.test")
    if qname == "negada.tres.test" and qtype == A:
        rcode, answer = 3, []
        authority = tres.match3("tres.test") + tres.cover3("zz.tres.test") + tres.cover3("*.tres.test")
    if qname == "semdados.optimus.test" and qtype == A:
        rcode, answer, authority = 0, [], optimus.nsec(qname)
    if qname == "real.curinga.optimus.test" and qtype == A:
        answer = optimus.rrset("*.curinga.optimus.test", A, as_name=qname)
        authority = optimus.nsec("zz.optimus.test")
    if qname == "semprova.curinga.optimus.test" and qtype == A:
        authority = []
    if qname == "roubada.test" and qtype == DS:
        rcode, answer, authority = 0, [], roubada.nsec("roubada.test")
    return rcode, answer, authority


TARGETS = ["eco.optimus.test", "a.livre.test"]
NAMES = [
    f"{n}.optimus.test"
    for n in [
        "eco", "apelido", "fora", "texto", "vazio", "nada", "adulterada", "vencida",
        "semassinatura", "negada", "semdados", "dois", "um.curinga", "real.curinga",
        "semprova.curinga", "eco.velho",
    ]
] + [
    f"{n}.tres.test" for n in ["eco", "nada", "um.curinga", "negada"]
] + [
    "eco.aberta.test", "nada.aberta.test", "eco.lenta.test", "nada.lenta.test", "a.livre.test",
    "a.filha.aberta.test",
    "a.roubada.test", "a.trocada.test", "a.novo.test", "nada",
]


def message(qname, qtype):
    rcode, answer, authority = respond(qname, qtype)
    head = struct.pack(">HHHHHH", 0x1234, 0x8180 | rcode, 1, len(answer), len(authority), 0)
    return head + wire(qname) + struct.pack(">HH", qtype, 1) + b"".join(answer + authority)


questions = {(".", DNSKEY)}
for qname in NAMES + ["tres.test"]:
    questions.add((qname, A))
    names = [qname] + [t for t in TARGETS] + [qname.replace("velho.optimus.test", "tres.test")]
    for name in names:
        parts = labels(name)
        for i in range(1, len(parts) + 1):
            suffix = ".".join(parts[-i:])
            questions.add((suffix, DS))
            if any(z.name == suffix and z.signed for z in zones):
                questions.add((suffix, DNSKEY))

out = b"".join(struct.pack(">H", len(m)) + m for m in (message(*q) for q in sorted(questions)))
pathlib.Path(__file__).with_name("zonas.bin").write_bytes(out)
print(f"{len(questions)} respostas, {len(out)} bytes")
print(f"ancora=.:{key_tag(root.dnskey)}:{ECDSA}:2:{root.ds()[4:].hex()}")
