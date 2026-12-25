# Benchmarks do Cockpit (2026-12-25)

- Commit: `8fe91ed-sujo`
- Comando: `cargo xtask bench-cockpit`
- CPU do host: Intel(R) Xeon(R) Processor @ 2.10GHz
- QEMU emulator version 8.2.2 (Debian 1:8.2.2+ds-0ubuntu1.20)

Contagens determinísticas de um quadro de 640x480 no tema e escala padrão. Gate: mais de 5% de piora em qualquer linha, ou cota acima de 24 MiB, falha.

Na T-874 (ADR 0091) a base foi medida de novo, porque o Repouso mudou de cara: `repouso_misturados` passou de 66237 para 789926 (fundo, halo e moldura em tela cheia, desenhados uma vez e depois copiados), e `superficies_bytes` ganhou a cópia dessa parte fixa. `tarefa_misturados` não mudou.

| Métrica | Valor |
|---|---:|
| `cota_bytes` | 18874368 |
| `superficies_bytes` | 3542016 |
| `boot_misturados` | 10900 |
| `boot_apresentados` | 289280 |
| `repouso_misturados` | 789926 |
| `repouso_apresentados` | 289280 |
| `conversa_misturados` | 9264 |
| `conversa_apresentados` | 289280 |
| `tarefa_misturados` | 255386 |
| `tarefa_apresentados` | 289280 |
| `foco_misturados` | 2033 |
| `foco_apresentados` | 289280 |
| `alerta_misturados` | 2647 |
| `alerta_apresentados` | 289280 |
| `resgate_misturados` | 4036 |
| `resgate_apresentados` | 289280 |

`misturados` é o trabalho do `forge` (cobertura misturada, sem contar a limpeza do fundo); `apresentados`, a área que o `displayd` manda ao vídeo. `cota_bytes` é a soma das cotas dos dois manifestos, o teto que o kernel impõe aos dois processos (o quadro do driver de vídeo é dele).

## Tempos no QEMU (informativo)

Do cenário `cockpit: modos` (TCG, build de teste em depuração). Não valem para a meta de 30 quadros por segundo. A entrega vai do `present` ao aviso de próximo quadro.

| Modo | Desenho | Entrega |
|---|---:|---:|
| repouso | 383803 µs | 276280 µs |
| repouso | 49596 µs | 269282 µs |
| repouso | 223482 µs | 820915 µs |
| repouso | 119154 µs | 765341 µs |
| repouso | 52734 µs | 423130 µs |
| repouso | 56259 µs | 282228 µs |
| repouso | 121518 µs | 887899 µs |
| repouso | 148988 µs | 796560 µs |
| tarefa | 146761 µs | 396780 µs |
| repouso | 55204 µs | 300010 µs |
| repouso | 114998 µs | 723954 µs |
| conversa | 60090 µs | 707992 µs |
| conversa | 30607 µs | 372036 µs |
| tarefa | 93639 µs | 400865 µs |
| tarefa | 94994 µs | 343607 µs |
| tarefa | 88793 µs | 269149 µs |
| tarefa | 120074 µs | 291301 µs |
| tarefa | 122455 µs | 325252 µs |
| tarefa | 129840 µs | 325519 µs |
| tarefa | 97510 µs | 278455 µs |
| tarefa | 160134 µs | 288300 µs |
| tarefa | 93845 µs | 281262 µs |
| tarefa | 99694 µs | 281155 µs |
| foco | 6639 µs | 279966 µs |
| foco | 3140 µs | 429053 µs |
| foco | 1811 µs | 268231 µs |
| alerta | 23226 µs | 277149 µs |
| resgate | 16758 µs | 306144 µs |
| repouso | 63422 µs | 305682 µs |

Heap mapeado (segmentos de 2 MiB): `cockpit` 8 MiB, `displayd` 2 MiB.

<!-- metricas: cota_bytes=18874368 superficies_bytes=3542016 boot_misturados=10900 boot_apresentados=289280 repouso_misturados=789926 repouso_apresentados=289280 conversa_misturados=9264 conversa_apresentados=289280 tarefa_misturados=255386 tarefa_apresentados=289280 foco_misturados=2033 foco_apresentados=289280 alerta_misturados=2647 alerta_apresentados=289280 resgate_misturados=4036 resgate_apresentados=289280 -->
