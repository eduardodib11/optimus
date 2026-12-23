# Benchmarks do Cockpit (2026-12-23)

- Commit: `50a4cd8-sujo`
- Comando: `cargo xtask bench-cockpit`
- CPU do host: Intel(R) Xeon(R) Processor @ 2.10GHz
- QEMU emulator version 8.2.2 (Debian 1:8.2.2+ds-0ubuntu1.20)

Contagens determinísticas de um quadro de 640x480 no tema e escala padrão. Gate: mais de 5% de piora em qualquer linha, ou cota acima de 24 MiB, falha.

| Métrica | Valor |
|---|---:|
| `cota_bytes` | 18874368 |
| `superficies_bytes` | 2384896 |
| `boot_misturados` | 7218 |
| `boot_apresentados` | 289280 |
| `repouso_misturados` | 66237 |
| `repouso_apresentados` | 289280 |
| `conversa_misturados` | 6423 |
| `conversa_apresentados` | 289280 |
| `tarefa_misturados` | 106637 |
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
| repouso | 200519 µs | 330496 µs |
| repouso | 148813 µs | 790396 µs |
| repouso | 149807 µs | 727997 µs |
| repouso | 119395 µs | 565352 µs |
| repouso | 135518 µs | 575102 µs |
| repouso | 166337 µs | 703018 µs |
| tarefa | 131859 µs | 304426 µs |
| tarefa | 42419 µs | 320195 µs |
| repouso | 56254 µs | 289410 µs |
| conversa | 18490 µs | 411212 µs |
| conversa | 4661 µs | 391633 µs |
| conversa | 24802 µs | 450354 µs |
| tarefa | 106313 µs | 716267 µs |
| foco | 20518 µs | 314760 µs |
| foco | 8425 µs | 710121 µs |
| alerta | 33419 µs | 364260 µs |
| resgate | 55557 µs | 494143 µs |
| repouso | 136379 µs | 575412 µs |

Heap mapeado (segmentos de 2 MiB): `cockpit` 6 MiB, `displayd` 2 MiB.

<!-- metricas: cota_bytes=18874368 superficies_bytes=2384896 boot_misturados=7218 boot_apresentados=289280 repouso_misturados=66237 repouso_apresentados=289280 conversa_misturados=6423 conversa_apresentados=289280 tarefa_misturados=106637 tarefa_apresentados=289280 foco_misturados=2034 foco_apresentados=289280 alerta_misturados=2635 alerta_apresentados=289280 resgate_misturados=4041 resgate_apresentados=289280 -->
