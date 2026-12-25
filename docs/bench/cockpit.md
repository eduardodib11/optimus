# Benchmarks do Cockpit (2026-12-23)

- Commit: `4d0f69d`
- Comando: `cargo xtask bench-cockpit`
- CPU do host: Intel(R) Xeon(R) Processor @ 2.10GHz
- QEMU emulator version 8.2.2 (Debian 1:8.2.2+ds-0ubuntu1.20)

Contagens determinísticas de um quadro de 640x480 no tema e escala padrão. Gate: mais de 5% de piora em qualquer linha, ou cota acima de 48 MiB, falha.

Na T-748, `tarefa_misturados` passou de 106637 para 131921 porque a cena mudou: a spec do `hudcli` ganhou o cartão do formulário. Os demais números são os de antes.

Na T-847, passou de 131921 para 255386 porque a cena mudou de novo: a spec do `hudcli` ganhou três listas para passar da altura da tela. Com a spec anterior, o código novo dá os mesmos 131921.

Na T-872, `cota_bytes` passou de 18874368 (18 MiB) para 50331648 (48 MiB) porque as cotas são as da tela de 1920x1080, e o teto passou a ser o de 48 MiB da ADR 0091. Medido no QEMU (TCG), o heap mapeado vai a 8 MiB no `cockpit` e 2 MiB no `displayd` em 1280x720, e a 12 MiB e 4 MiB em 1920x1080; as superfícies são 3,4 MiB e 7,7 MiB. O pico é maior que o medido depois do quadro: o `forge` aloca um acumulador do tamanho do que preenche, até 7,7 MiB num cartão de tela cheia. Nada confere ainda o uso contra os 24 MiB do Lite (T-878).

| Métrica | Valor |
|---|---:|
| `cota_bytes` | 50331648 |
| `superficies_bytes` | 2384896 |
| `boot_misturados` | 7218 |
| `boot_apresentados` | 289280 |
| `repouso_misturados` | 66237 |
| `repouso_apresentados` | 289280 |
| `conversa_misturados` | 6423 |
| `conversa_apresentados` | 289280 |
| `tarefa_misturados` | 255386 |
| `tarefa_apresentados` | 289280 |
| `foco_misturados` | 2034 |
| `foco_apresentados` | 289280 |
| `alerta_misturados` | 2635 |
| `alerta_apresentados` | 289280 |
| `resgate_misturados` | 4041 |
| `resgate_apresentados` | 289280 |

`misturados` é o trabalho do `forge` (cobertura misturada, sem contar a limpeza do fundo); `apresentados`, a área que o `displayd` manda ao vídeo. `cota_bytes` é a soma das cotas dos dois manifestos, o teto que o kernel impõe aos dois processos (o quadro do driver de vídeo é dele).

## Tempos no QEMU (informativo)

Do cenário `cockpit: modos` (build de teste, depuração). Em TCG não valem para a meta de 30 quadros por segundo. A entrega vai do `present` ao aviso de próximo quadro.

| Modo | Desenho | Entrega |
|---|---:|---:|
| repouso | 136451 µs | 237462 µs |
| repouso | 56951 µs | 263322 µs |
| repouso | 49025 µs | 244103 µs |
| repouso | 87643 µs | 257672 µs |
| repouso | 132886 µs | 571283 µs |
| tarefa | 63038 µs | 249957 µs |
| repouso | 56296 µs | 250972 µs |
| conversa | 17927 µs | 261465 µs |
| conversa | 3307 µs | 246088 µs |
| conversa | 11755 µs | 246349 µs |
| tarefa | 35812 µs | 281088 µs |
| foco | 13202 µs | 265870 µs |
| foco | 2061 µs | 319036 µs |
| alerta | 21065 µs | 267310 µs |
| resgate | 25190 µs | 382700 µs |
| repouso | 55662 µs | 245635 µs |
| repouso | 52058 µs | 224344 µs |

Heap mapeado (segmentos de 2 MiB): `cockpit` 6 MiB, `displayd` 2 MiB.

<!-- metricas: cota_bytes=50331648 superficies_bytes=2384896 boot_misturados=7218 boot_apresentados=289280 repouso_misturados=66237 repouso_apresentados=289280 conversa_misturados=6423 conversa_apresentados=289280 tarefa_misturados=255386 tarefa_apresentados=289280 foco_misturados=2034 foco_apresentados=289280 alerta_misturados=2635 alerta_apresentados=289280 resgate_misturados=4041 resgate_apresentados=289280 -->
