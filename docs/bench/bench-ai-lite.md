# Desempenho da IA, perfil lite (2026-12-27)

- Commit: `dba7920`
- Comando: `cargo xtask bench-ai --profile lite`
- CPU do host: Intel(R) Xeon(R) 6973P-C
- QEMU emulator version 8.2.2 (Debian 1:8.2.2+ds-0ubuntu1.20), KVM
- Máquina: 1 CPU(s), 512 MiB; modelo granite-4.0-350m em `Q4_K_M`, cache KV em 8 bits
- Prefixo de sistema: 1086 tokens; até 64 tokens por resposta

| Medida | Valor | Meta (SDD 15.2) | |
|---|---:|---:|---|
| Tokens por segundo | 40.34 | ≥ 3 | dentro |
| Primeiro token, prefixo reaproveitado | 474 ms | ≤ 3000 ms | dentro |
| Primeiro token, a frio | 16931 ms | sem meta | |
| Pico de memória | 341 MiB | ≤ 400 MiB | dentro |

## De onde vem o pico

| Parte | MiB |
|---|---:|
| Pesos do modelo (páginas grandes) | 228 |
| Caches KV (páginas grandes) | 60 |
| Kernel, firmware e processos | 53 |

Reserva de páginas grandes: 304 MiB; memória comum gerenciada: 193 MiB.

## Como ler

A primeira conversa calcula o prefixo inteiro; a segunda, do mesmo cliente, o reaproveita. Os tokens por segundo são os da segunda. O AVX-512 não entrou: o protótipo da T-823 empatou com o AVX2 no cache e na memória (ADR 0084, item 2). Gate: o pico não pode piorar mais de 5%; os tempos, o mesmo, só quando a CPU do host é a da base.

<!-- metricas: tokens_s_x100=4034 primeiro_token_ms=474 primeiro_token_frio_ms=16931 pico_mib=341 -->
