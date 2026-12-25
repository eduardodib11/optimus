# Benchmarks do Cockpit (2026-12-25)

- Commit: `1d72315`
- Comando: `cargo xtask bench-cockpit`
- CPU do host: Intel(R) Xeon(R) Processor @ 2.30GHz
- QEMU emulator version 8.2.2 (Debian 1:8.2.2+ds-0ubuntu1.20)

Contagens determinísticas de um quadro de 640x480 no tema e escala padrão. Gate: mais de 5% de piora em qualquer linha, ou cota acima de 48 MiB, falha.

Na T-874 (ADR 0091) a base foi medida de novo, porque o desenho mudou: `repouso_misturados` passou de 66237 para 789926 (fundo, halo e moldura em tela cheia, desenhados uma vez e depois copiados), `boot_misturados` de 7218 para 10900 e `conversa_misturados` de 6423 para 9264 (a esfera com meridianos), e `superficies_bytes` ganhou a cópia da parte fixa. `tarefa_misturados` não mudou.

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
| repouso | 296168 µs | 215182 µs |
| repouso | 38465 µs | 198435 µs |
| repouso | 32441 µs | 219272 µs |
| repouso | 35251 µs | 324434 µs |
| repouso | 43111 µs | 295345 µs |
| repouso | 57475 µs | 286622 µs |
| repouso | 36072 µs | 257129 µs |
| tarefa | 111263 µs | 248472 µs |
| repouso | 71927 µs | 308478 µs |
| repouso | 42849 µs | 319381 µs |
| conversa | 16745 µs | 263822 µs |
| conversa | 14063 µs | 263113 µs |
| conversa | 26648 µs | 323600 µs |
| tarefa | 141601 µs | 433139 µs |
| tarefa | 147946 µs | 487597 µs |
| tarefa | 160020 µs | 446244 µs |
| tarefa | 106674 µs | 238944 µs |
| tarefa | 135963 µs | 291255 µs |
| tarefa | 130563 µs | 321397 µs |
| tarefa | 135629 µs | 351031 µs |
| tarefa | 86725 µs | 250528 µs |
| tarefa | 140665 µs | 419191 µs |
| foco | 13109 µs | 259831 µs |
| foco | 8911 µs | 386424 µs |
| alerta | 19214 µs | 248667 µs |
| resgate | 18544 µs | 403532 µs |
| repouso | 136487 µs | 353979 µs |
| repouso | 51137 µs | 250526 µs |

Heap mapeado (segmentos de 2 MiB): `cockpit` 8 MiB, `displayd` 2 MiB.

<!-- metricas: cota_bytes=50331648 superficies_bytes=3542016 boot_misturados=10900 boot_apresentados=289280 repouso_misturados=789926 repouso_apresentados=289280 conversa_misturados=9264 conversa_apresentados=289280 tarefa_misturados=255386 tarefa_apresentados=289280 foco_misturados=2033 foco_apresentados=289280 alerta_misturados=2647 alerta_apresentados=289280 resgate_misturados=4036 resgate_apresentados=289280 -->
