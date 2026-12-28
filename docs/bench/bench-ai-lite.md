# Desempenho da IA, perfil lite (2026-12-27)

- Commit: `36d4df0`
- Comando: `cargo xtask bench-ai --profile lite`
- CPU do host: AMD EPYC 7763 64-Core Processor
- QEMU emulator version 8.2.2 (Debian 1:8.2.2+ds-0ubuntu1.20), KVM
- Máquina: 1 CPU(s), 512 MiB; modelo granite-4.0-350m em `Q4_K_M`, cache KV em 8 bits
- Prefixo de sistema: 1086 tokens; até 64 tokens por resposta

| Medida | Valor | Meta (SDD 15.2) | |
|---|---:|---:|---|
| Tokens por segundo | 42.50 | ≥ 3 | dentro |
| Primeiro token, prefixo reaproveitado | 488 ms | ≤ 3000 ms | dentro |
| Primeiro token, a frio | 16836 ms | sem meta | |
| Pico de memória | 339 MiB | ≤ 400 MiB | dentro |

## De onde vem o pico

| Parte | MiB |
|---|---:|
| Pesos do modelo (páginas grandes) | 228 |
| Caches KV (páginas grandes) | 60 |
| Kernel, firmware e processos | 51 |

Reserva de páginas grandes: 304 MiB; memória comum gerenciada: 193 MiB.

## Como ler

A primeira conversa calcula o prefixo inteiro; as cinco seguintes, do mesmo cliente, o reaproveitam. O primeiro token e os tokens por segundo são a mediana dessas cinco. O AVX-512 não entrou: o protótipo da T-823 empatou com o AVX2 no cache e na memória (ADR 0084, item 2). Gate: o pico não pode piorar mais de 5%; os tempos, o mesmo, só quando a CPU do host é a da base.

<!-- metricas: tokens_s_x100=4250 primeiro_token_ms=488 primeiro_token_frio_ms=16836 pico_mib=339 -->
