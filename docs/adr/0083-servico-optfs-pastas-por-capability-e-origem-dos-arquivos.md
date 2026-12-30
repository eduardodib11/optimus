# ADR 0083: Serviço `optfs`: pastas por capability e origem dos arquivos

- Status: aceita (aprovada pelo Eduardo em 2026-12-24)
- Data: 2026-12-24
- Origem: backlog do M8, T-803 (SDD v1.0, seções 7.4, 9.1, 9.3, 9.4, 12.3 e 12.8)
- Relaciona-se com: ADR 0033 (esboço de `optimus.fs`), 0034 (manifesto), 0052 e 0065 (OptFS e snapshots), 0053 (chaves), 0056 (item 7, cache), 0074 (Faixa), 0085 e 0086

## Contexto

O M5 entregou o OptFS como biblioteca, e só o `drvcli`, de teste, a usa. Nenhum serviço da imagem monta o volume `data`. O AI Core precisa dele para três coisas: a memória da IA (`/data/ai`), as ferramentas de arquivos e o log do `auditd`.

A proveniência (SDD 12.3) também depende do disco. Se a IA baixa uma página, salva num arquivo e o lê no dia seguinte, o conteúdo continua sendo `EXTERNAL`. Sem a etiqueta gravada junto do arquivo, salvar e reler vira um jeito de lavar a origem.

## Decisão

1. **Um processo `optfs` por volume** (SDD 9.4), hoje só o `data`. Ele abre a partição no `storaged`, pede a senha pelo `keyd` e monta. Enquanto o volume está trancado, toda chamada devolve `Locked`.
2. **Capability de pasta.** O manifesto pede `fs:dir:<pasta>:<ro|rw>` (o tipo `Fs` já existe no formato OMAN). O `svcmgr` registra a pasta no `optfs` e entrega ao serviço um endpoint com o badge dela. O caminho é sempre relativo a essa pasta: `..`, caminho absoluto e link simbólico que saia dela são recusados. Quem não tem a necessidade não tem endpoint.
3. **Contratos** (`idl/optimus/fs.oidl`, no formato da ADR 0033):
   - `Directory@1`: `list`, `stat`, `open`, `create`, `mkdir`, `rename`, `remove`;
   - `File@1`: `read` e `write` por uma região compartilhada, `sync`, `truncate`;
   - `Files@1`: as ferramentas da IA (ADR 0085), com os métodos `@tool`. Só o `ai-exec` a recebe, sobre a pasta do usuário, e ele não recebe `Directory@1`. Assim, todo efeito da IA num arquivo passa por um método que exige autorização do `policyd` quando a classe pede (ADR 0086).
4. **Origem gravada no arquivo.** Cada arquivo tem um atributo `origem` com o conjunto de etiquetas do SDD 12.3 (`USER`, `SYSTEM`, `LOCAL`, `EXTERNAL`, `AI`). O `optfs` o grava, nunca o cliente direto:
   - quem escreve declara as etiquetas, e o `optfs` só **acrescenta** às que o arquivo já tem;
   - um serviço pode ter a origem fixada no manifesto; o que o `fetchd` grava é sempre `EXTERNAL`;
   - arquivo sem o atributo é lido como `EXTERNAL`;
   - tirar `EXTERNAL` de um arquivo é ação R3 ("confiar neste arquivo"), com confirmação física;
   - `rename` mantém as etiquetas; copiar soma as da fonte.
   O atributo usa a chave `Xattr` que o formato já tem (`docs/spec/optfs.md`), então o layout em disco não muda de versão.
5. **Lixeira e desfazer.** `trash` move para `.lixeira` na mesma pasta do usuário, com o caminho antigo. Antes do primeiro passo com efeito de um plano, o `optfs` tira um snapshot (SDD 9.3), a pedido do `ai-exec`. Ficam os 8 últimos snapshots da IA, por no máximo 7 dias, todos com o nome começado por `ia-` (`optfs::AI_SNAPSHOT`).
6. **Senha pela Faixa.** O `keyd` passa a pedir a senha do volume por `Trusted@1` (tipo senha) quando há tela, e pelo console quando não há. A ADR 0053, item 4, previa isso com ADR própria: é esta. O `keyd` entra na lista de quem tem `Trusted@1` (ADR 0074, item 6). A senha não passa pelo `optfs` nem pelo `cockpit`.
7. **Cache.** O `optfs` usa o `CachedIo` com blocos em objeto `LAZY`, registrado no `memd` (T-733 e T-749). Com isso o despejo sob pressão, hoje só exercitado por testes, ganha um serviço real.
8. **Partição de modelos.** Os modelos que vêm com a imagem ficam numa partição própria, `models`, um OptFS só leitura no modo de integridade por hash (ADR 0052), que o `modeld` abre com a biblioteca. São dados públicos e conferidos por assinatura (ADR 0084): cifrá-los custaria tempo de carga sem proteger nada, e eles precisam estar disponíveis antes da senha. O SDD 9.1 os põe em `data`; esse segue sendo o lugar dos modelos que o usuário instalar por conta própria (M11).

## Alternativas consideradas

- **`ai-memory` e `auditd` com a biblioteca OptFS dentro deles, cada um numa partição:** sem serviço novo, mas o `keyd` entregaria chaves do volume a mais processos e não haveria arquivos do usuário para a IA mexer. Rejeitada.
- **Origem num banco à parte:** um `rename` ou uma restauração separaria o arquivo da etiqueta. Rejeitada.
- **Arquivo sem etiqueta vale `LOCAL`:** mais cômodo, mas qualquer falha ao etiquetar abriria a porta à injeção. Rejeitada.
- **Um snapshot por passo:** o `reclaim` varre o volume (ADR 0065), e o custo cresceria com cada ação. Rejeitada; um por plano basta para desfazer.

## Consequências

- O `lib/optfs` ganha `rename`, `truncate` e atributos por arquivo, que hoje não tem.
- O `optfs` está fora da TCB e vê os dados em claro (lacuna 4 do modelo de ameaças). Um `optfs` tomado também poderia mentir a origem. O risco continua aceito, e a ação R3 não depende da etiqueta para pedir confirmação.
- O layout do disco de teste do `xtask` ganha a partição `models`.
- Qualquer mudança no que está acima exige ADR nova.

## Decisões aprovadas

1. Serviço `optfs` com pasta por capability declarada no manifesto.
2. Origem gravada em cada arquivo, só cresce; sem etiqueta vale `EXTERNAL`.
3. Modelos da imagem numa partição `models` sem cifra, assinada.
4. Senha do volume pedida na Faixa de Confiança.

## Notas de implementação (T-818, 2026-12-24)

- O `keyd` pede a senha por `Trusted@1` (`services/keyd/src/senha.rs`) e cai no console quando não há Faixa ao alcance ou o `displayd` responde `NoDisplay`. Esc na faixa vale como `Cancelled`.
- A chave de recuperação continua só no console. Por isso `create_volume` exige console mesmo com tela. Mostrá-la na tela fica para uma ADR ou tarefa própria.
- O `keyd` espera a resposta na `Notification` e confere o pedido a cada 0,5 s, porque um `displayd` reiniciado o esquece sem sinalizar. Aí o pedido é refeito. Não há prazo: a faixa não tem como retirar um pedido aberto.
- Os cenários de drivers do `xtask` usam `services/keyd/console.toml` (sem a Faixa), e seguem digitando a senha no console. O cenário `keyd: senha pela Faixa` roda com os do `displayd`.

## Notas de implementação (T-816, 2026-12-25)

- O manifesto escreve a pasta como `fs:dir:/data/<pasta>:<ro|rw>`: sempre abaixo de `/data` (nunca o volume inteiro), sem nome vazio, `.` ou `..`. `svc:optimus.fs.Directory` é recusado, no `mkmanifest` e no `svcmgr`.
- Cada `fs:dir:` vira um endpoint próprio (`kind` 4 no descritor, `name_hash` do caminho do manifesto). O badge é o do cliente com a posição da necessidade mais 1 a partir do bit 48.
- O "registro" do item 2 é por consulta: no primeiro pedido de um badge, o `optfs` pergunta ao `svcmgr` (`Supervisor.folder`, 1.7), que só responde a quem provê `Directory`. O `svcmgr` não chama o `optfs` (como na ADR 0068, item 2), e a resposta vale de novo depois de um reinício do `optfs`.
- O OptFS ainda não tem link simbólico (os objetos são arquivo ou pasta), então não há link para fora. Quando houver, o `resolve` tem de recusar o que sai da pasta.
- A pasta que não existe no volume dá `NotFound`. Criar a de um `fs:dir:…:rw` e recusar com `ReadOnly` a escrita numa pasta `ro` ficam com a escrita (T-815).
- As regras e listas do usuário do `policyd` (`/data/policy`, ADR 0086) não entram aqui: precisam de escrita.

## Notas de implementação (T-817, 2026-12-26)

- A origem fixada no manifesto é um terceiro campo da pasta: `fs:dir:/data/<pasta>:<ro|rw>:<user|system|local|external|ai>`. O `svcmgr` a põe nos bits 56 a 60 do badge (`oman::ORIGIN_SHIFT`), sem chamada nova. Ela vale no lugar da declarada em tudo o que o serviço cria ou grava, e é somada no `truncate` e no `rename` dele.
- `optimus.fs` passa a 1.1: `Directory` ganha `origin`, `create_labeled` e `mkdir_labeled`, e `File`, `write_labeled`. Os métodos antigos gravam `External`, que é o que vale uma declaração vazia.
- Pastas também têm origem, a do nome. As que o `optfs` cria (a do manifesto e `.lixeira`) são `System`; as que `trash` e `restore` recriam levam a das originais.
- A biblioteca não tem como tirar etiqueta: o `files.trust` (R3) fica para a T-845, que também decide com que etiquetas o arquivo confiado fica. Voltar a um snapshot traz o conteúdo e as etiquetas daquele instante.
- Não há cópia no `optfs`: somar as etiquetas da fonte é de quem copia, que as lê por `origin`.

## Notas de implementação (T-848, 2026-12-26)

- `optimus.fs` passa a 1.2: `Directory` ganha `drop_ai_snapshots`, que só a pasta `/data/ai` com escrita pode chamar e que apaga todos os snapshots de nome começado por `ia-` (`optfs::AI_SNAPSHOT`, ADR 0087, item 10). A T-845 tem de usar esse prefixo nos snapshots automáticos da IA.

## Notas de implementação (T-845, 2026-12-26)

- A pasta do usuário é `/data/user`, criada no primeiro uso com origem `System`. Os caminhos de `Files@1` são relativos a ela.
- O `optfs` atende `Files@1` num endpoint próprio, só para quem tem a necessidade (o `ai-exec`). Antes de um passo R2 ou R3 ele resgata a autorização no `policyd` com o hash do pedido; sem resposta, nega. O `policyd` é opcional no manifesto: sem ele, o `Directory` segue e o R2 e o R3 são negados.
- `files.trust` (só arquivos) tira `External`, soma `User` e mantém as outras etiquetas.
- `files.move` ganhou `labels`, para um nome que veio de texto de fora não perder a origem.
- O desfazer devolve só a pasta do usuário ao snapshot, não o volume, que também guarda a auditoria. Antes de voltar, guarda o estado atual, e o número devolvido desfaz o desfazer. Ficam os 8 últimos snapshots da IA, por no máximo 7 dias, todos com o nome começado por `ia-` (`optfs::AI_SNAPSHOT`). Enquanto um snapshot existir, o desfazer traz de volta até o que `files.delete_forever` apagou.
- O `ai-exec` tira o snapshot antes do primeiro passo de cada plano que muda arquivos; sem conseguir, o passo falha.
- Desde a T-889, "desfazer" é um comando fixo do `ai-router` (ADR 0081, item 4), que vira `Exec.desfazer` (`optimus.ai` 1.2). O `ai-exec` guarda em RAM o snapshot dos últimos 8 pedidos que mudaram arquivos, pergunta antes de voltar e chama o `undo`. Não é ferramenta: o planejador não tem como pedir. O `memory.forget` esvazia a lista, e um `ai-exec` reiniciado começa sem ela.
- Desde a T-919, o `cockpit` tem `fs:dir:/data/cockpit:rw` e guarda ali a redução de movimento, os atalhos do usuário e os painéis fixados (specs e `instantaneo`; um `fluxo` volta sem dados). A IA não alcança essa pasta, e o desfazer não a muda. A lista de desfazer segue no `ai-exec`. O `memory.forget` não apaga um painel fixado que repita o item: soltar o painel o tira do arquivo na gravação seguinte, mas o arquivo da vez anterior ainda o tem até a outra.

## Notas de implementação (T-863, ADR 0100, item 1, 2026-12-27)

- `files.write` sobre um arquivo com conteúdo o leva inteiro para `.lixeira`, no mesmo caminho e com as mesmas etiquetas, e cria outro no lugar, com a origem dos dois. É a regra do `files.trash`: se já há um com esse caminho na lixeira, o mais antigo vira `nome~N`. Nada é copiado, e tudo cai na mesma transação. Um arquivo vazio é gravado no lugar.
- `files.create`, `files.write` e `files.move` respondem `BadPath` para a lixeira e o que está nela.

## Notas de implementação (T-863, ADR 0100, item 2, 2026-12-27)

- `optimus.fs` passa a 1.3. `Files.undo_to(auth, snapshot, made)` é a ferramenta `files.undo`, R3, que o `optfs` só faz com o resgate aceito e com `made` igual à hora do snapshot. `Files.snapshot_time` diz essa hora (0: não havia relógio). O `undo` antigo responde `Denied`.
- A pergunta é só a da Faixa, com a hora no relógio que ela mesma mostra. A do Cockpit saiu: ele não prova que o usuário respondeu. Se o snapshot já não existe, o `ai-exec` diz isso sem perguntar.
- `files.undo` está no catálogo, para o `policyd` e o `optfs` o conferirem, mas fora do que o planejador, a gramática e a ponte conhecem (`catalogo::do_plano`).

## Notas de implementação (T-863, ADR 0100, item 4, 2026-12-27)

- A soma de `LOCAL` é só no que `files.read`, `files.list` e `files.search` devolvem (`optfs::seen`). A etiqueta gravada não muda, e o `Directory` continua dizendo a gravada.
- Um arquivo que a IA grava com o que leu de outro fica com `LOCAL` gravado, porque ela o declara.
