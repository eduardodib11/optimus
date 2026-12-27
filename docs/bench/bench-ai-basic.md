# Desempenho da IA, perfil basic (2026-12-27)

- Commit: `36d4df0`
- Comando: `cargo xtask bench-ai --profile basic`
- CPU do host: AMD EPYC 7763 64-Core Processor
- QEMU emulator version 8.2.2 (Debian 1:8.2.2+ds-0ubuntu1.20), KVM
- Máquina: 4 CPU(s), 8192 MiB; modelo granite-4.2-3b em `Q4_K_M`, cache KV em 8 bits
- Prefixo de sistema: 1135 tokens; até 64 tokens por resposta

| Medida | Valor | Meta (SDD 15.2) | |
|---|---:|---:|---|
| Tokens por segundo | 9.71 | ≥ 8 | dentro |
| Primeiro token, prefixo reaproveitado | 2598 ms | ≤ 2000 ms | **fora** |
| Primeiro token, a frio | 106380 ms | sem meta | |
| Pico de memória | 2394 MiB | sem meta | |

## De onde vem o pico

| Parte | MiB |
|---|---:|
| Pesos do modelo (páginas grandes) | 2142 |
| Caches KV (páginas grandes) | 170 |
| Kernel, firmware e processos | 82 |

Reserva de páginas grandes: 7954 MiB; memória comum gerenciada: 194 MiB.

## Como ler

A primeira conversa calcula o prefixo inteiro; as cinco seguintes, do mesmo cliente, o reaproveitam. O primeiro token e os tokens por segundo são a mediana dessas cinco. O AVX-512 não entrou: o protótipo da T-823 empatou com o AVX2 no cache e na memória (ADR 0084, item 2). Gate: o pico não pode piorar mais de 5%; os tempos, o mesmo, só quando a CPU do host é a da base.

<!-- metricas: tokens_s_x100=971 primeiro_token_ms=2598 primeiro_token_frio_ms=106380 pico_mib=2394 -->
