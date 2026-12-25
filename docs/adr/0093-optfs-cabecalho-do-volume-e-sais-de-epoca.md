# ADR 0093: Cabeçalho do volume OptFS em bytes e onde ficam os sais de época

- Status: aceita (aprovada pelo Eduardo em 2026-12-24)
- Data: 2026-12-24
- Origem: backlog do M8, T-814
- Relaciona-se com: ADR 0052 (layout, itens 1 e 3), 0053 (chaves, itens 2 e 3), 0065 (sem raiz das raízes), 0083 (serviço `optfs`)

## Contexto

Para montar o volume `data`, o serviço `optfs` precisa do cabeçalho (keyslots) e dos sais de época, sem os quais nenhum bloco cifrado abre.

- A ADR 0053, item 3, diz o que o cabeçalho leva, mas não os bytes. `docs/spec/optfs.md` só reserva o bloco 0 e o último.
- A ADR 0052, item 3, põe os sais numa árvore de épocas dentro da raiz das raízes. A raiz das raízes não existe (ADR 0065). Além disso, os nós dessa árvore seriam cifrados com a chave de uma época, cujo sal estaria dentro dela mesma. Como está escrita, a árvore não abre.
- Hoje só o cenário de teste do `drvcli` monta um volume cifrado, com um cabeçalho próprio que guarda até 8 épocas.

## Decisão

### 1. Cabeçalho (bloco 0, com cópia no último bloco)

| Deslocamento | Tam. | Campo |
|---|---|---|
| 0 | 8 | `OPTFSVH1` |
| 8 | 4 | versão (1) |
| 12 | 1 | AEAD (0 ChaCha20-Poly1305, 1 AES-256-GCM) |
| 13 | 1 | modo de integridade (1 AEAD) |
| 14 | 1 | quantidade de keyslots (1 a 8) |
| 15 | 1 | zero |
| 16 | 16 | UUID do volume |
| 32 | 808 | 8 keyslots de 101 bytes (`optcrypt::keyring::Slot`); os não usados são zero |
| 840 | 3224 | zeros |
| 4064 | 32 | HMAC-SHA-256 com K_cab dos bytes 0..4064 |

### 2. Tabela de épocas (blocos 4 a 9, com cópia nos blocos 10 a 15)

Os blocos 4 a 15 já são reservados e ficam fora da área alocável.

| Deslocamento | Tam. | Campo |
|---|---|---|
| 0 | 8 | `OPTFSEP1` |
| 8 | 16 | UUID do volume |
| 24 | 4 | índice do bloco na tabela (0 a 5) |
| 28 | 4 | sais usados neste bloco (0 a 126) |
| 32 | 4032 | 126 sais de 32 bytes; o sal `i` é o da época `índice × 126 + i + 1` |
| 4064 | 32 | HMAC-SHA-256 com K_cab dos bytes 0..4064 |

- Uma montagem cria época nova só antes da primeira escrita. Montar só para ler não gasta nada.
- Ordem para criar a época: gravar o bloco principal, `flush`, gravar a cópia, `flush`, e só então cifrar com ela.
- Na leitura vale o bloco principal. Se o MAC dele falhar, vale a cópia. Se os dois falharem num bloco que o superbloco diz usado, o volume não monta.
- **Limite:** 756 montagens com escrita. Cheia a tabela, o volume monta só para leitura e registra o motivo.

### 3. O que fica igual

O superbloco, o ponteiro e os nós não mudam. A montagem confere o HMAC do superbloco, como a ADR 0052, item 6, já pede.

## Alternativas consideradas

- **Implementar a árvore de épocas da ADR 0052.** Não tem limite, mas exige a raiz das raízes e uma árvore só com hash, autenticada pelo HMAC do superbloco. É um trabalho grande no `lib/optfs` antes de qualquer montagem. Adiada.
- **Sais dentro do cabeçalho.** Cabem só cerca de 100 épocas.
- **Cadeia de blocos na área alocável.** Sem limite, mas o alocador e o `reclaim` passariam a ter de conhecer esses blocos.

## Consequências

- O `lib/optfs-format` ganha o leitor do cabeçalho e da tabela, com alvo de fuzz, e `docs/spec/optfs.md` as duas tabelas acima.
- Antes de o limite ser alcançado em uso real, uma ADR nova traz a árvore de épocas e a migração.
- Quem cria o volume (numa partição em branco) é assunto da T-815. A T-814 só monta volumes que já existem.
- Qualquer mudança no que está acima exige ADR nova.
