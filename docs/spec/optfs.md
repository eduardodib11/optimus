# Layout em bytes do OptFS

Fonte: ADR 0052. Este arquivo e `lib/optfs-format` precisam concordar; divergir da ADR exige ADR nova. Inteiros em little-endian. Bloco de 4 KiB.

## Regiões da partição

| Bloco | Conteúdo |
|---|---|
| 0 | Cabeçalho do volume (ADR 0053); cópia no último bloco |
| 1 | Reservado |
| 4 a 9 | Tabela de sais de época (ADR 0093) |
| 10 a 15 | Cópia da tabela |
| 2, 3 | Superblocos A e B (o txg `t` grava em `2 + t % 2`) |
| 16 em diante | Área alocável, em grupos de 32 768 blocos (128 MiB) |

## Cabeçalho do volume (um bloco; ADR 0093)

| Deslocamento | Tam. | Campo |
|---|---|---|
| 0 | 8 | `OPTFSVH1` |
| 8 | 4 | versão (1) |
| 12 | 1 | AEAD (0 ChaCha20-Poly1305, 1 AES-256-GCM) |
| 13 | 1 | modo de integridade (1 AEAD) |
| 14 | 1 | quantidade de keyslots (1 a 8) |
| 15 | 1 | zero |
| 16 | 16 | UUID do volume |
| 32 | 808 | 8 keyslots de 101 bytes; os não usados são zero |
| 840 | 3224 | zeros |
| 4064 | 32 | HMAC-SHA-256 com K_cab dos bytes 0..4064 |

## Bloco da tabela de épocas (ADR 0093)

| Deslocamento | Tam. | Campo |
|---|---|---|
| 0 | 8 | `OPTFSEP1` |
| 8 | 16 | UUID do volume |
| 24 | 4 | índice do bloco na tabela (0 a 5) |
| 28 | 4 | sais usados neste bloco (0 a 126) |
| 32 | 4032 | 126 sais de 32 bytes; o sal `i` é o da época `índice × 126 + i + 1` |
| 4064 | 32 | HMAC-SHA-256 com K_cab dos bytes 0..4064 |

## Criação e escrita (T-815)

- **Partição em branco:** sem cabeçalho que decodifique, sem superbloco de txg 3 em diante e, ou com a tabela de épocas só com a época 1 (criação interrompida), ou sem tabela e com zeros nos blocos 0–3, 16, 32 e no último (onde outros sistemas de arquivos põem o superbloco). Só nela o `optfs` cria um volume.
- **Ordem da criação:** tabela de épocas, superbloco do txg 1 (sem raiz), árvore vazia e superbloco do txg 2, e por último o cabeçalho. Uma queda no meio deixa a partição criável, mesmo com o cabeçalho pela metade. Não se cria volume maior do que se grava (16 GiB).
- **Escrita:** um commit por mudança. A primeira da montagem marca os blocos alcançados pelo superbloco em vigor, pelos snapshots e pelo de reserva, e cria a época. Commit que falha no meio deixa o volume só leitura até a próxima montagem.
- **Volume cheio:** 64 blocos (no máximo 1/16 do volume) ficam guardados. Abaixo disso só passa a mudança que não toma mais blocos do que solta, para sempre ser possível apagar.
- **Conteúdo embutido:** arquivo de até 1023 bytes fica no item de extent (1 byte de tipo mais os dados); a partir daí, em blocos.
- **Lixeira:** `.lixeira/<caminho antigo>` dentro da pasta do usuário; um homônimo mais antigo vira `nome~N` (o nome é encurtado para caber em 255 bytes). Limite conhecido: apagar uma pasta cujo caminho já existe na lixeira (porque algo de dentro dela foi apagado antes) põe o conteúdo antigo em `pasta~N`, e é de lá que ele se restaura.

## Ponteiro de bloco (72 bytes)

| Deslocamento | Tam. | Campo |
|---|---|---|
| 0 | 8 | `endereço` |
| 8 | 8 | `nascimento` (txg) |
| 16 | 4 | `tamanho_lógico` (até 131 072) |
| 20 | 4 | `tamanho_físico` (múltiplo de 4096, até 131 072) |
| 24 | 4 | `tipo`: bits 0–7 nível, 8–15 bloco (0 nó, 1 dados, 2 mapa de bits), 16–23 compressão (0 nenhuma, 1 LZ4), 24–31 integridade (0 hash, 1 AEAD) |
| 28 | 12 | `nonce` (AEAD: época `u32` e contador `u64`; hash: zero) |
| 40 | 32 | `autenticação` (AEAD: tag de 16 bytes e 16 zeros; hash: SHA-256) |

O ponteiro nulo é todo zero.

## Superbloco (um bloco)

| Deslocamento | Tam. | Campo |
|---|---|---|
| 0 | 8 | `OPTFSSB1` |
| 8 | 4 | versão (1) |
| 12 | 4 | reservado (0) |
| 16 | 16 | UUID do volume |
| 32 | 8 | txg |
| 40 | 4 | modo de integridade (0 hash, 1 AEAD) |
| 44 | 4 | reservado (0) |
| 48 | 72 | ponteiro da raiz das raízes |
| 120 | 8 | tamanho do volume em blocos |
| 128 | 4 | épocas de chave usadas |
| 132 | 4 | reservado (0) |
| 136 | 8 | blocos livres |
| 144 | 3888 | reservado (0) |
| 4032 | 32 | SHA-256 dos bytes 0..4032 |
| 4064 | 32 | HMAC-SHA-256 dos bytes 0..4064 com a chave de cabeçalho (zero no modo hash) |

## Nó de árvore

Cabeçalho de 64 bytes: `OFNd` (0), nível u8 (4), 0 (5), itens u16 (6), árvore dona u64 (8), txg u64 (16), endereço do próprio bloco u64 (24), zeros até 64.

Chave de 24 bytes: objeto u64 (0), tipo u8 (8: 0 inode, 1 dirent, 2 extent, 3 xattr), 7 zeros, deslocamento u64 (16). A ordem é a lexicográfica de `(objeto, tipo, deslocamento)`.

Itens `xattr` do objeto 0 são o registro dos snapshots. Nos outros objetos, o de deslocamento 0 é a origem (ADR 0083, item 4): um byte com os bits de `Origin` do `fs.oidl` (1 User, 2 System, 4 Local, 8 External, 16 Ai). Ele sai junto com o objeto. Sem o item, ou com um valor que o leitor não entende, o objeto conta como `External`.
