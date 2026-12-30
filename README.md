# Optimus OS

Sistema operacional escrito do zero em Rust, em que o usuário conversa com uma IA
que se apresenta como o próprio sistema. Por baixo, um microkernel pequeno e
determinístico com capabilities garante segurança e desempenho.

A arquitetura está congelada no SDD v1.0; mudanças entram como nova ADR em
`docs/adr/`.

## Começando

Requisitos no host: `rustup`, QEMU (`qemu-system-x86_64`) e OVMF.

```sh
cargo xtask build    # compila kernel, optboot e bibliotecas
cargo xtask image    # monta a ESP em target/esp
cargo xtask modelos  # baixa, confere e empacota os modelos em .omdl (--modelo sintetico: sem rede)
cargo xtask run      # dá boot no QEMU com serial no terminal
cargo xtask test     # unitários, smoke test de boot, testes de kernel e de usuário no QEMU
cargo xtask test display # dois clientes compostos pelo displayd no virtio-gpu, conferidos por captura
cargo xtask test kernel  # só os testes de kernel (harness com isa-debug-exit)
cargo xtask test user    # testes de usuário: o serviço utest do bootfs roda no anel 3 (--falha-proposital: inclui um teste que falha, o comando sai com erro)
cargo xtask test smp     # testes de kernel, pânico SMP, 10⁶ alternâncias entre CPUs, 10⁵ shootdowns (release) e okfuzz de 20 s com -smp 2, 4 e 8 (--smp N: só N)
cargo xtask fuzz       # okfuzz (um processo por CPU ligada; --smp N, --seconds S, --seed S)
cargo xtask test stress  # estresse SMP no build de depuração, 30 min com -smp 4 (--smp N, --minutes M)
cargo xtask bench    # IPC e troca de contexto em release; relatório em docs/bench (metas só valem em KVM)
cargo xtask bench-cockpit # custo por modo e memória do Cockpit (T-743); base em docs/bench/cockpit.md
cargo xtask bench-ai --profile lite  # tokens/s, primeiro token e memória da IA com o modelo real (T-866); medio usa o 1B, basic o 3B
cargo xtask perfil   # uma volta de IPC e uma de troca, instrução a instrução (gdb com Python); relatório em docs/bench
cargo xtask check    # fmt, clippy e allowlist de unsafe
cargo xtask kani     # provas Kani das capabilities (exige o Kani no host; roda no CI em PR que muda cap/)
```

Se o OVMF não estiver num caminho conhecido, aponte `OVMF_CODE` e `OVMF_VARS`
para os arquivos `.fd`.

### QEMU para o AMD-Vi

Os boots com `-device amd-iommu` (`cargo xtask test iommu`) precisam do QEMU
10.1 ou mais novo: até o 10.0 o `amd-iommu` não atualiza a cauda do log de
eventos, e o kernel não vê falta de DMA nenhuma (ADR 0055). O script compila
só o `x86_64-softmmu` em `target/qemu-amd`:

```sh
export OPTIMUS_QEMU_AMD=$(tools/qemu-amd.sh)
cargo xtask test iommu
```

## Licença

Apache-2.0. Contribuições exigem DCO; veja [CONTRIBUTING.md](CONTRIBUTING.md).
