#!/bin/bash
# Experimento da T-905 (não vai para a main): mede o IPC de vários kernels no
# mesmo host, alternando as rodadas. O serviço e o carregador são os mesmos.
set -eu
R=$(git rev-parse --show-toplevel)
cd "$R"
cargo xtask image --release --cmdline test=bench >/tmp/image.log 2>&1 || { tail -50 /tmp/image.log; exit 1; }
K=/tmp/kernels; mkdir -p $K
F=$'-C\x1fcode-model=kernel\x1f-C\x1frelocation-model=pie'
build() { # nome dir env...
  local name=$1 dir=$2; shift 2
  (cd "$dir" && env CARGO_ENCODED_RUSTFLAGS="$F" CARGO_TARGET_DIR="/tmp/t-$name" "$@" \
    cargo build -q --release --package okernel --target x86_64-unknown-none)
  strip -o "$K/$name.elf" "/tmp/t-$name/x86_64-unknown-none/release/okernel"
}
git worktree add -q /tmp/base origin/main

LTO="CARGO_PROFILE_RELEASE_LTO=fat CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1"
build base /tmp/base $LTO
if ! git diff --quiet origin/main HEAD -- kernel; then
  build novo "$R" $LTO
fi
run() { # nome smp
  cp "$K/$1.elf" target/esp/EFI/optimus/okernel.elf
  cp /usr/share/OVMF/OVMF_VARS_4M.fd /tmp/vars.fd
  timeout 120 qemu-system-x86_64 -machine q35 -m 512M -smp "$2" -display none \
    -serial stdio -no-reboot -device virtio-rng-pci \
    -device isa-debug-exit,iobase=0xf4,iosize=0x04 \
    -drive if=pflash,format=raw,readonly=on,file=/usr/share/OVMF/OVMF_CODE_4M.fd \
    -drive if=pflash,format=raw,file=/tmp/vars.fd \
    -drive format=raw,file=fat:rw:target/esp ${ACCEL--enable-kvm -cpu host} </dev/null >/tmp/serial.log 2>&1 || true
  local ipc troca
  ipc=$(grep -o 'bench: ipc_call_reply_recv .*' /tmp/serial.log | grep -o 'mediana_ns=[0-9]*' | cut -d= -f2)
  troca=$(grep -o 'bench: troca_de_contexto_entre_processos .*' /tmp/serial.log | grep -o 'mediana_ns=[0-9]*' | cut -d= -f2)
  local mesmo
  mesmo=$(grep -o 'bench: troca_de_contexto_mesmo_processo .*' /tmp/serial.log | grep -o 'mediana_ns=[0-9]*' | cut -d= -f2)
  echo "BOOT|$CPU|$1|smp$2|$ipc|$troca|$mesmo"
  echo "MEDIDA|$CPU|$1|smp$2|ipc=${ipc:-FALHOU}|troca=${troca:-?}"
  if [ "$2" = 1 ]; then grep -o 'bench: custo .*' /tmp/serial.log | sed "s/^bench: custo/CUSTO|$CPU|$1|/" || true; fi
  [ -n "$ipc" ] || tail -20 /tmp/serial.log
}
CPU=$(grep -m1 'model name' /proc/cpuinfo | cut -d: -f2 | xargs)
for i in ${ROUNDS-1 2 3 4 5}; do
  for s in 1 4; do
    for k in $K/*.elf; do run "$(basename "$k" .elf)" $s; done
  done
done
