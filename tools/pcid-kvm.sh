#!/bin/bash
# Experimento da T-905 (não vai para a main): testes de TLB com PCID, e com
# as gerações quebradas de propósito (os testes têm de falhar).
set -u
cd "$(git rev-parse --show-toplevel)"
boot() { # nome smp
  cp /usr/share/OVMF/OVMF_VARS_4M.fd /tmp/vt.fd
  timeout ${T:-100} qemu-system-x86_64 -machine q35 -m 512M -smp "$2" -display none \
    -serial stdio -no-reboot -device virtio-rng-pci \
    -device isa-debug-exit,iobase=0xf4,iosize=0x04 \
    -drive if=pflash,format=raw,readonly=on,file=/usr/share/OVMF/OVMF_CODE_4M.fd \
    -drive if=pflash,format=raw,file=/tmp/vt.fd \
    -drive format=raw,file=fat:rw:target/esp ${ACCEL--enable-kvm -cpu host} </dev/null 2>&1 |
    grep -aE 'ktest|PCID|PÂNICO|FALTA' | sed "s/^/TESTE|$1|smp$2|/" | cut -c1-200
}
img() { OPTIMUS_KTEST_DEBUG=1 cargo xtask image --cmdline "test=kernel ktest=$1" >/tmp/img.log 2>&1 || tail -30 /tmp/img.log; }
img smp.pcid; boot certo 1; boot certo 2; boot certo 4
[ -n "${SO_CERTO-}" ] && exit
F=kernel/okernel/src/ksmp/tlb.rs; G=kernel/okernel/src/tlb.rs
cp $F /tmp/f; sed -i 's/SPACE_TAGS.bump(tlb::tag_of(cr3));/let _ = 0;/' $F; git diff $F | tail -8
img smp.pcid_espaco; boot sem-geracao 2; cp /tmp/f $F
cp $G /tmp/g; sed -i 's/^            self.bump(tag);$//' $G; git diff $G | tail -8
img smp.pcid_etiqueta; boot sem-geracao-na-morte 2; cp /tmp/g $G
