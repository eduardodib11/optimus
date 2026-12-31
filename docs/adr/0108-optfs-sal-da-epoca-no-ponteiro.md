# ADR 0108: O sal da época vai no ponteiro de bloco, e o OptFS deixa de ter limite de montagens

- Status: proposta
- Data: 2026-12-30
- Origem: T-924 (pendências do M0 ao M8)
- Relaciona-se com: ADR 0052 (altera os itens 2 e 3), 0053 (altera o item 2), 0065, 0093 (altera o item 2 e tira o limite), 0107 (proposta, T-922)

## Contexto

Cada montagem que grava cria uma época de cifra com um sal aleatório de 32 bytes (ADR 0053). Os sais ficam numa tabela de 756 lugares (ADR 0093). Na 757ª montagem com escrita o volume vira só leitura para sempre, sem conserto. Com um boot por dia são dois anos. Se o `logd` passar a gravar em toda partida (T-922), todo boot conta.

A ADR 0093 deixou para depois a árvore de épocas da ADR 0052. Há um caminho menor. O ponteiro de bloco no modo AEAD tem 32 bytes de `autenticação`, dos quais a tag usa 16. Os outros 16 são sempre zero.

## Decisão

1. **O sal vai no ponteiro.** No modo AEAD, os bytes 16 a 31 de `autenticação` guardam o sal da época que selou o bloco. O sal passa a ter 16 bytes, de `ostd::rand::secure_fill`. A derivação é a mesma: `K_x,e = HKDF-Expand(K_x, "época" ‖ e ‖ s)`.
2. **A tabela deixa de crescer.** A primeira escrita de uma montagem sorteia o sal e soma 1 à época, sem gravar nada antes do commit. São duas escritas e dois `flush` a menos.
3. **Sal zero quer dizer tabela.** Um ponteiro com os 16 bytes em zero foi selado por uma época antiga, e o sal vem da tabela da ADR 0093, que passa a ser só lida. Um sorteio que dê zero é recusado.
4. **Superbloco versão 2**, só no modo AEAD. O campo do deslocamento 132, hoje reservado, diz quantas épocas estão na tabela. O campo `épocas` segue com o número da última. A leitura aceita as versões 1 e 2. O modo hash (`models` e a imagem A/B) continua na versão 1, sem mudança.
5. **Volume antigo monta e se converte sozinho** no primeiro commit, sem recifrar nada. Blocos antigos, inclusive os de snapshots, continuam legíveis pela tabela. Um volume já cheio volta a aceitar escrita.
6. **Volume novo nasce na versão 2**, com a tabela vazia. O bloco dela ainda é gravado na criação, porque é ele que marca uma criação interrompida. A primeira escrita depois da criação tira essa marca, para um volume em uso nunca passar por partição em branco.
7. **Memória limitada.** O `optfs` guarda as chaves das últimas 32 épocas lidas e deriva de novo as outras quando precisa.

## Por que continua seguro

- O nonce só se repetiria com a mesma época e o mesmo sal. Com 128 bits aleatórios por montagem, a chance de dois sais iguais em 2³² montagens fica perto de 2⁻⁶⁵. Isso vale depois de uma queda e com uma cópia antiga do disco restaurada, como na ADR 0053.
- O sal não é segredo: a tabela atual já o guarda em claro.
- Ninguém troca o sal sem ser notado. O ponteiro está dentro do nó pai, que é autenticado, e o da raiz está no superbloco, coberto pelo HMAC.

## Alternativas consideradas

- **Árvore de épocas da ADR 0052:** sem limite, mas pede uma árvore só com hash, cópia própria e um alocador e um `reclaim` que a conheçam. Muito mais código para o mesmo resultado.
- **Tabela maior, com blocos de índice na área alocável:** só empurra o limite, e o alocador também teria de conhecer esses blocos.
- **Recifrar os blocos antigos e reusar os lugares da tabela:** exige varrer o volume, e os snapshots seguram blocos antigos.
- **Uma época para várias montagens, com o contador gravado:** a ADR 0053 já recusou, porque uma queda ou uma cópia restaurada repete o nonce.

## Consequências

- O limite que sobra é o `u32` da época: mais de 4 bilhões de montagens com escrita.
- **Sem volta:** um Optimus anterior a esta mudança não abre um volume convertido. Entre o primeiro e o segundo commit ele ainda monta o estado de antes da conversão. A imagem A/B ainda não está pronta, então nenhum slot será anterior a isto se o código entrar antes dela.
- O ponteiro no modo AEAD fica sem bytes livres.
- Perder os dois exemplares de um bloco da tabela só atinge volumes criados antes desta mudança.
- A T-922 deixa de ter custo por partida.
- `docs/spec/optfs.md`, o `lib/optfs-format` e os alvos de fuzz mudam junto. Testes: 2.000 montagens com escrita, volume da versão 1 com a tabela cheia, snapshot antigo depois da conversão e queda em cada escrita da conversão.
- Qualquer mudança no que está acima exige ADR nova.
