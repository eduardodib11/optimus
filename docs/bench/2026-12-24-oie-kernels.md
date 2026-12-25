# Kernels do oie no host (T-823)

- Data: 2026-12-24
- Comando: `cargo run --release -p oie --example medir`
- Host: VM de nuvem com 4 CPUs Intel Xeon de 2,3 GHz (AVX2, FMA, F16C, AVX-512 com VNNI). Um QEMU dos testes usava uma das CPUs durante a medição.

Bytes de peso lidos por segundo no produto de matriz por vetor, com 2.048 valores por linha. "Cache" é uma matriz de 128 KiB, o teto do cálculo; "memória" é uma de 512 MiB. Cada token gerado lê o modelo inteiro da memória, então a última coluna dá o teto de tokens por segundo.

| Nível | Formato | cache, 1 thread | memória, 1 thread | memória, 4 threads |
|---|---|---:|---:|---:|
| SSE2 | `Q4_K` | 5,7 GB/s | 5,2 GB/s | 13,2 GB/s |
| SSE2 | `Q5_K` | 5,8 GB/s | 5,6 GB/s | 10,7 GB/s |
| SSE2 | `Q8_0` | 8,4 GB/s | 6,8 GB/s | 13,6 GB/s |
| SSE2 | `F16` | 7,3 GB/s | 6,1 GB/s | 14,3 GB/s |
| AVX2 | `Q4_K` | 18,2 GB/s | 12,3 GB/s | 20,1 GB/s |
| AVX2 | `Q5_K` | 15,8 GB/s | 12,1 GB/s | 23,8 GB/s |
| AVX2 | `Q8_0` | 19,4 GB/s | 11,1 GB/s | 25,7 GB/s |
| AVX2 | `F16` | 40,5 GB/s | 12,4 GB/s | 27,8 GB/s |

Entre execuções, as colunas de uma thread variam até uns 20%. A de quatro threads varia muito mais: o `Q4_K` em AVX2 deu de 20 a 41 GB/s, conforme o que a máquina fazia ao lado.

O `Q6_K` (ADR 0092) entrou depois, com a máquina livre e a leitura antecipada desde o início:

| Nível | Formato | cache, 1 thread | memória, 1 thread | memória, 4 threads |
|---|---|---:|---:|---:|
| SSE2 | `Q6_K` | 6,8 GB/s | 6,1 GB/s | 14,2 GB/s |
| AVX2 | `Q6_K` | 22,5 GB/s | 12,2 GB/s | 31,1 GB/s |

## Leitura antecipada dos pesos

Sem `prefetcht0`, uma thread lia os pesos da memória a um terço do que a mesma máquina entrega. Com o pedido 2 KiB adiante:

| Nível | Formato | sem | com |
|---|---|---:|---:|
| AVX2 | `Q4_K` | 4,6 GB/s | 13,2 GB/s |
| AVX2 | `Q5_K` | 5,1 GB/s | 12,7 GB/s |
| AVX2 | `Q8_0` | 4,7 GB/s | 14,0 GB/s |
| SSE2 | `Q4_K` | 2,2 GB/s | 5,2 GB/s |
| SSE2 | `F16` | 2,1 GB/s | 6,1 GB/s |

Distâncias de 1 a 4 KiB dão o mesmo resultado, dentro da variação; 512 bytes é pouco. No `F16` em AVX2 não houve ganho claro, e ele ficou sem.

## AVX-512 com VNNI

A ADR 0084, item 2, só o aceita se a medição mostrar ganho. Um protótipo de `Q4_K` com `vpdpbusd` em ZMM, com o mesmo resultado bit a bit e a mesma leitura antecipada, foi comparado com o AVX2 na mesma sessão:

| | cache, 1 thread | memória, 1 thread |
|---|---:|---:|
| AVX2 | 18,2 a 19,2 GB/s | 12,3 a 13,2 GB/s |
| AVX-512 com VNNI | 17,5 a 19,2 GB/s | 12,2 a 13,1 GB/s |

Não houve ganho, então o nível não entra. O protótipo não foi otimizado além disso e só rodou nesta CPU; a T-866 mede o motor inteiro e pode reabrir a questão.
