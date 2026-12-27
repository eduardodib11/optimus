# Desempenho da IA, perfil medio (2026-12-27)

- Commit: `231c9bf`
- Comando: `cargo xtask bench-ai --profile medio`
- CPU do host: AMD EPYC 7763 64-Core Processor
- QEMU emulator version 8.2.2 (Debian 1:8.2.2+ds-0ubuntu1.20), KVM
- Máquina: 4 CPU(s), 4096 MiB; modelo granite-4.0-1b em `Q4_K_M`, cache KV em 8 bits
- Prefixo de sistema: 1086 tokens; até 64 tokens por resposta

| Medida | Valor | Meta (SDD 15.2) | |
|---|---:|---:|---|
| Tokens por segundo | 15.77 | sem meta |  |
| Primeiro token, prefixo reaproveitado | 1325 ms | sem meta |  |
| Primeiro token, a frio | 58377 ms | sem meta | |
| Pico de memória | 1216 MiB | sem meta | |

## De onde vem o pico

| Parte | MiB |
|---|---:|
| Pesos do modelo (páginas grandes) | 978 |
| Caches KV (páginas grandes) | 170 |
| Kernel, firmware e processos | 68 |

Reserva de páginas grandes: 3870 MiB; memória comum gerenciada: 194 MiB.

## Como ler

A primeira conversa calcula o prefixo inteiro; a segunda, do mesmo cliente, o reaproveita. Os tokens por segundo são os da segunda. O AVX-512 não entrou: o protótipo da T-823 empatou com o AVX2 no cache e na memória (ADR 0084, item 2). Gate: o pico não pode piorar mais de 5%; os tempos, o mesmo, só quando a CPU do host é a da base.

<!-- metricas: tokens_s_x100=1577 primeiro_token_ms=1325 primeiro_token_frio_ms=58377 pico_mib=1216 -->
