# Benchmarks do Cockpit (2026-12-25)

- Commit: `c185724`
- Comando: `cargo xtask bench-cockpit`
- CPU do host: Intel(R) Xeon(R) Processor @ 2.10GHz
- QEMU emulator version 8.2.2 (Debian 1:8.2.2+ds-0ubuntu1.20)

Contagens determinísticas de um quadro de 640x480 no tema e escala padrão. Gate: mais de 5% de piora em qualquer linha, ou cota acima de 48 MiB, falha.

Na T-874 (ADR 0091) a base foi medida de novo, porque o desenho mudou: `repouso_misturados` passou de 66237 para 789926 (fundo, halo e moldura em tela cheia, desenhados uma vez e depois copiados), `boot_misturados` de 7218 para 10900 e `conversa_misturados` de 6423 para 9264 (a esfera com meridianos), e `superficies_bytes` ganhou a cópia da parte fixa. `tarefa_misturados` não mudou.

Na T-875 só `tarefa_misturados` mudou, de 255386 para 329647: a spec ganhou o cartão, com os degraus, a face de vidro e a barra de título.

Na T-872, `cota_bytes` passou de 18874368 (18 MiB) para 50331648 (48 MiB) porque as cotas são as da tela de 1920x1080, e o teto passou a ser o de 48 MiB da ADR 0091. Em 1920x1080 cada quadro tem 7,7 MiB, e o `cockpit` guarda três (superfície, quadro de trás e a parte fixa do núcleo, da T-874), além do acumulador que o `forge` aloca do tamanho do que preenche (até outros 7,7 MiB num cartão de tela cheia). Medido no QEMU (TCG) com um cartão de tela cheia, o `cockpit` passa com 34 MiB de cota; o manifesto dá 40. O heap mapeado do `displayd` é de 2 MiB em 1280x720 e 4 MiB em 1920x1080. Nada confere ainda o uso contra os 24 MiB do Lite (T-878).

| Métrica | Valor |
|---|---:|
| `cota_bytes` | 50331648 |
| `superficies_bytes` | 3542016 |
| `boot_misturados` | 10900 |
| `boot_apresentados` | 289280 |
| `repouso_misturados` | 789926 |
| `repouso_apresentados` | 289280 |
| `conversa_misturados` | 9264 |
| `conversa_apresentados` | 289280 |
| `tarefa_misturados` | 329647 |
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
| repouso | 327512 µs | 237545 µs |
| repouso | 50411 µs | 231911 µs |
| repouso | 43562 µs | 236070 µs |
| repouso | 40310 µs | 239417 µs |
| tarefa | 177903 µs | 225826 µs |
| repouso | 45107 µs | 263299 µs |
| conversa | 14686 µs | 278997 µs |
| conversa | 14303 µs | 273275 µs |
| conversa | 16270 µs | 273163 µs |
| tarefa | 109613 µs | 234963 µs |
| tarefa | 118612 µs | 252712 µs |
| tarefa | 118548 µs | 243937 µs |
| tarefa | 158309 µs | 305827 µs |
| tarefa | 121489 µs | 246217 µs |
| tarefa | 120221 µs | 223247 µs |
| tarefa | 107060 µs | 217843 µs |
| tarefa | 120197 µs | 264227 µs |
| tarefa | 119577 µs | 232176 µs |
| tarefa | 127521 µs | 248064 µs |
| tarefa | 127508 µs | 271066 µs |
| tarefa | 140281 µs | 334916 µs |
| tarefa | 167344 µs | 247530 µs |
| foco | 7294 µs | 260557 µs |
| foco | 1815 µs | 256227 µs |
| alerta | 30495 µs | 288480 µs |
| resgate | 21774 µs | 296133 µs |
| resgate | 7532 µs | 237373 µs |
| repouso | 43502 µs | 230249 µs |
| repouso | 47757 µs | 294977 µs |
| repouso | 53469 µs | 280379 µs |
| repouso | 44553 µs | 228938 µs |
| repouso | 53982 µs | 245138 µs |

Heap mapeado (segmentos de 2 MiB): `cockpit` 8 MiB, `displayd` 2 MiB.

<!-- metricas: cota_bytes=50331648 superficies_bytes=3542016 boot_misturados=10900 boot_apresentados=289280 repouso_misturados=789926 repouso_apresentados=289280 conversa_misturados=9264 conversa_apresentados=289280 tarefa_misturados=329647 tarefa_apresentados=289280 foco_misturados=2033 foco_apresentados=289280 alerta_misturados=2647 alerta_apresentados=289280 resgate_misturados=4036 resgate_apresentados=289280 -->
