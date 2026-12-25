# Benchmarks do Cockpit (2026-12-25)

- Commit: `5b5fae9`
- Comando: `cargo xtask bench-cockpit`
- CPU do host: Intel(R) Xeon(R) Processor @ 2.10GHz
- QEMU emulator version 8.2.2 (Debian 1:8.2.2+ds-0ubuntu1.20)

Contagens determinísticas de um quadro de 640x480 no tema e escala padrão. Gate: mais de 5% de piora em qualquer linha, ou cota acima de 24 MiB, falha.

Na T-874 (ADR 0091) a base foi medida de novo, porque o desenho mudou: `repouso_misturados` passou de 66237 para 789926 (fundo, halo e moldura em tela cheia, desenhados uma vez e depois copiados), `boot_misturados` de 7218 para 10900 e `conversa_misturados` de 6423 para 9264 (a esfera com meridianos), e `superficies_bytes` ganhou a cópia da parte fixa. `tarefa_misturados` não mudou.

Na T-875 só `tarefa_misturados` mudou, de 255386 para 324655: a spec ganhou o cartão, com os degraus, a face de vidro e a barra de título.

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
| `tarefa_misturados` | 324655 |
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
| repouso | 357098 µs | 236571 µs |
| repouso | 57749 µs | 240704 µs |
| repouso | 55875 µs | 247895 µs |
| repouso | 50746 µs | 209174 µs |
| tarefa | 142865 µs | 201223 µs |
| repouso | 48190 µs | 251070 µs |
| conversa | 19995 µs | 247030 µs |
| conversa | 11795 µs | 251805 µs |
| conversa | 15473 µs | 247235 µs |
| tarefa | 119228 µs | 248899 µs |
| tarefa | 107855 µs | 256009 µs |
| tarefa | 118861 µs | 247092 µs |
| tarefa | 116746 µs | 252931 µs |
| tarefa | 115314 µs | 228461 µs |
| tarefa | 114141 µs | 208348 µs |
| tarefa | 114439 µs | 246304 µs |
| tarefa | 114042 µs | 244463 µs |
| tarefa | 112577 µs | 235525 µs |
| tarefa | 114700 µs | 242220 µs |
| tarefa | 110215 µs | 241707 µs |
| tarefa | 111054 µs | 317632 µs |
| foco | 7006 µs | 264835 µs |
| foco | 1749 µs | 268159 µs |
| alerta | 21930 µs | 240477 µs |
| resgate | 17017 µs | 260210 µs |
| resgate | 5055 µs | 264866 µs |
| repouso | 53180 µs | 235140 µs |
| repouso | 53976 µs | 247333 µs |
| repouso | 54989 µs | 250694 µs |
| repouso | 52135 µs | 209187 µs |

Heap mapeado (segmentos de 2 MiB): `cockpit` 8 MiB, `displayd` 2 MiB.

<!-- metricas: cota_bytes=18874368 superficies_bytes=3542016 boot_misturados=10900 boot_apresentados=289280 repouso_misturados=789926 repouso_apresentados=289280 conversa_misturados=9264 conversa_apresentados=289280 tarefa_misturados=324655 tarefa_apresentados=289280 foco_misturados=2033 foco_apresentados=289280 alerta_misturados=2647 alerta_apresentados=289280 resgate_misturados=4036 resgate_apresentados=289280 -->
