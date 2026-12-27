# ADR 0086: `policyd`: OPL, autorização de uso único e `auditd`

- Status: aceita (aprovada pelo Eduardo em 2026-12-24)
- Data: 2026-12-24
- Origem: backlog do M8, T-806 (SDD v1.0, seções 7.3, 12.5, 12.6 e 13); lacunas 2 e 6 do modelo de ameaças
- Relaciona-se com: ADR 0019, 0034 (badges), 0053 (`keyd`), 0074 (Faixa, itens 6 e 7), 0083, 0085

## Contexto

O `policyd` está na TCB e o `ai-exec` não. O SDD manda que o sistema continue seguro se qualquer processo fora da TCB for tomado (seção 13). Só que o SDD 12.1 dá ao `ai-exec` as capabilities das ferramentas e a tarefa de pedir confirmação: um `ai-exec` tomado simplesmente não perguntaria e chamaria a ferramenta. O modelo de ameaças já aponta essa lacuna e propõe que a ferramenta exija uma decisão verificável do `policyd`.

## Decisão

1. **Quem pede a confirmação é o `policyd`.** Só ele recebe `Trusted@1` para confirmar ações da IA. A Faixa mostra o nome `policyd`, e o resumo é montado por ele, de um modelo fixo por ferramenta com os argumentos reais, a origem deles e o risco. O `ai-exec` não escreve nenhuma palavra desse texto. Isto muda o SDD 12.1 (o `ai-exec` "pede confirmação") e a ADR 0074, item 6.
2. **Autorização de uso único.** Antes de um passo R2 ou R3, o `ai-exec` chama `Policy@1.autorizar(ferramenta, argumentos, etiquetas)`. A resposta é `negado(motivo)` ou um número de autorização. O `policyd` guarda, para esse número, a ferramenta, o BLAKE3 dos argumentos codificados em OIDL, o serviço que pediu e um prazo de 60 s.
3. **A ferramenta confere.** O serviço que executa (`optfs`, `fetchd`, `ai-memory`) recebe o número no parâmetro `auth`, refaz o hash dos argumentos que realmente recebeu e chama `Redeem@1.resgatar(auth, ferramenta, hash, chamador)`. O `policyd` responde sim uma vez só. Argumento trocado, serviço diferente, número repetido ou vencido dão não, e a ação não acontece. R0 e R1 não passam por isso.
4. **Classes fixas no código do `policyd`**, abaixo de qualquer regra (SDD 12.5):

   | Classe | Regra de base |
   |---|---|
   | R0, R1 | livre, com registro |
   | R2 | livre se nada tem `EXTERNAL`; senão, confirmação |
   | R3 | confirmação física sempre |
   | R4 | negado sempre |

   A "confirmação na tela" do R2 também acontece na Faixa. Fazê-la no `cockpit` criaria um segundo caminho de confirmação, fora da TCB.
5. **OPL.** Regras declarativas, na forma do SDD 12.6: `rule "nome" { when <condição> then deny | confirm(...) }`. A condição usa só a ferramenta, o risco, os argumentos, as etiquetas e listas nomeadas. Sem laço, sem chamada, sem estado além de contadores de taxa. **Uma regra só endurece:** entre a base e todas as regras que casam, vale a mais severa, e a linguagem não tem `permit`. Gramática em `docs/spec/opl.md`.
6. **De onde vêm as regras.** As de fábrica são compiladas no build para um formato binário e vão no bootfs (a assinatura da imagem chega com o Secure Boot, no M10). As do usuário ficam em `/data/policy` e se somam. A IA pode propor uma regra; ela só entra depois de confirmação física. Afrouxar uma regra do usuário também é R3. Afrouxar uma de fábrica não existe no M8, porque o SDD exige para isso o app Configurações.
7. **Falha fechada.** `policyd` fora do ar, resposta fora do prazo, Faixa sem tela (`NoDisplay`) ou resumo que não cabe: a ação R2 com `EXTERNAL` ou R3 não acontece. Um argumento longo aparece com começo, fim e tamanho, e o resumo diz que foi encurtado.
8. **Taxa.** Até 3 confirmações por pedido e 20 por hora. Acima disso o pedido para e o usuário é avisado, para que ninguém seja vencido pelo cansaço de confirmar.
9. **`auditd`.** Log somente-anexo em `/data/audit`, em segmentos. Cada registro leva o BLAKE3 do anterior. A cada 1024 registros ou uma hora fecha uma época, e o `keyd` assina a cabeça dela com uma chave Ed25519 que nunca sai dele, derivada para esse uso. Quem escreve: `policyd`, `ai-exec` e `fetchd`. O registro diz quem, qual ferramenta, a decisão, as etiquetas, o hash dos argumentos e um resumo de até 160 caracteres, nunca o conteúdo de arquivos ou páginas.
10. **Auditoria obrigatória para efeito.** O `policyd` grava a decisão **antes** de responder. Se o `auditd` não confirma, R2 e R3 são negados. R0 e R1 seguem, com fila de até 64 registros. Nenhuma ferramenta apaga ou altera o log, e desligá-lo é R4.

## Alternativas consideradas

- **Só o `ai-exec` consulta a política, como no SDD:** menos chamadas, mas a garantia some se ele for tomado. Rejeitada.
- **As capabilities das ferramentas R3 ficam no `policyd`, que executa a ação:** também fecha a lacuna, mas põe código de arquivos e de rede na TCB. Rejeitada.
- **Capability descartável do kernel no lugar do número:** é elegante, mas o serviço continuaria precisando ligar a capability aos argumentos, e cada passo criaria e revogaria objetos. Rejeitada.
- **Assinar cada registro do log:** mais forte e mais caro; o encadeamento com assinatura por época é o que o SDD 7.3 pede.

## Consequências

- **O que isto garante:** com o `ai-exec`, o `oie`, o planejador e o leitor todos tomados, nenhuma ação R3 acontece sem uma tecla ou clique do usuário na Faixa, com os argumentos reais à vista.
- **O que não garante:** um `ai-exec` tomado pode mentir as etiquetas e passar um R2 como se viesse do usuário. O dano fica no que é reversível (lixeira, snapshot do plano). Um serviço de ferramenta tomado faz o que as capabilities dele permitem.
- Cada passo R2 ou R3 custa duas chamadas IPC a mais, irrelevantes perto da inferência.
- O `policyd` entra na TCB com código novo: `forbid(unsafe_code)`, sem heap nas decisões, provas de propriedade no host e fuzz do OPL e dos argumentos.
- A cadeia do `auditd` detecta adulteração, não impede quem tem o disco e a chave de apagar tudo. O contador anti-rollback espera o TPM (M10).
- Qualquer mudança no que está acima exige ADR nova.

## Decisões aprovadas

1. O `policyd` pede a confirmação e escreve o resumo, no lugar do `ai-exec`.
2. Autorização de uso único, conferida pelo serviço que executa, em R2 e R3.
3. OPL só endurece; no M8 nada afrouxa as regras de fábrica.
4. Sem registro no `auditd`, nenhuma ação R2 ou R3.

## Notas de implementação (T-835, parte 1, 2026-12-25)

- Contrato em `idl/optimus/policy.oidl`: `authorize` e `status` (`Policy@1`), `redeem` (`Redeem@1`). `authorize` responde na hora: se há confirmação, o número já volta, mas só vale depois que `status` disser que o usuário aceitou. Uma chamada presa até a resposta prenderia o `policyd`, como na ADR 0074.
- **O que entra no hash:** o corpo do pedido da ferramenta como vai no fio, com os 8 bytes de `auth` em zero (`policyd::args_hash`). O serviço refaz a conta sobre o corpo que recebeu, sem recodificar nada.
- Um resgate errado com o número certo (argumento, ferramenta ou serviço trocado) também gasta a autorização. O serviço que pediu é o badge inteiro, com a geração: a autorização morre com a instância. A tentativa vai para o registro como `Misused`, com o que chegou no resgate.
- O prazo de 60 s conta da decisão; numa confirmação, da resposta do usuário.
- Etiqueta ausente vale `EXTERNAL`, e a origem que o próprio pedido manda gravar (`labels` de `files.write`) soma às dos argumentos e vale também nas regras, como o contexto. Já o contexto em zero quer dizer que não há fluxo implícito.
- O resumo tem até 160 caracteres. Argumento de texto vai entre aspas, com `"` e `\` escapados. De uma URL, o servidor nunca é cortado: se não cabe, a ação é negada. Uma URL com dado `LOCAL` aparece inteira ou é negada (ADR 0090, item 5). Etiquetas aparecem como `externa`, `IA`, `local`, `sistema` e `você`.
- O registro leva um resumo sem conteúdo: não tem o texto de `files.write` e, de uma URL com dado `LOCAL`, só o servidor. O hash dele é o do resgate em R2 e R3 e o do corpo inteiro em R0 e R1.
- Os tetos contam as perguntas que a Faixa mostrou. A que ela não chegou a mostrar é negada e não conta.
- As regras de fábrica são `data/policy/fabrica.opl`, compiladas para dentro do binário do `policyd`, que já vai no bootfs com o hash conferido: não há arquivo separado a ler.
- **Falta, e por ora só endurece:** os contadores de taxa da OPL. Uma regra que os consulta sempre se aplica. As regras e listas do usuário são lidas desde a T-883 (ADR 0099); como nada grava em `/data/policy`, a lista de domínios visitados está vazia e toda `web.fetch` de um domínio novo pede confirmação.

## Notas de implementação (T-835, parte 2, 2026-12-25)

- O serviço é `services/policyd/src/main.rs`: uma thread, sem heap, prioridade 140 (ADR 0081), cota de 768 KiB. `Policy@1` e `Redeem@1` são endpoints separados, e cada um só atende o seu contrato: quem pede não resgata.
- A resposta da Faixa é perguntada a cada 50 ms, nunca esperada, e cada chamada ao `displayd` tem prazo de 2 s. Um usuário que não responde deixa a confirmação aberta, e as seguintes recebem `Busy`.
- Uma pergunta que já não vale sai da Faixa, por `withdraw` (`Trusted@1.1`), que tira todos os pedidos de um tipo de quem chama. Acontece quando o `displayd` não responde a `confirm` a tempo (a pergunta pode abrir depois, com o número perdido), quando quem pediu desistiu de esperar o número e quando chega uma instância nova de quem pediu. A que se perdeu no `displayd` conta para os tetos, porque o usuário pode tê-la visto. Enquanto a Faixa não confirma a retirada, nenhuma outra pergunta abre.
- `authorize` pode levar uns 8 s no pior caso, com o `displayd` parado. Quem chama com prazo menor perde o pedido e tem de fazer outro.
- Passar de um teto põe um aviso na Faixa (item 8), no máximo um por hora, porque ele também ocupa a tela. Retirar uma pergunta não tira o aviso: senão quem passou do teto o apagaria desistindo de outro pedido. Um aviso perdido porque o `displayd` caiu não é repetido antes de uma hora.
- Se o `displayd` cai com a confirmação aberta, ela é negada com `NoDisplay`. O `policyd` não pergunta de novo por conta própria. Se quem cai é o `policyd`, as autorizações vivas se perdem, o que também nega.
- **Sem `auditd`, nada R2 ou R3 passa.** Ele chega na T-836. Até lá, na imagem normal, todo pedido R2 ou R3 recebe `NoAudit` (item 10). Só na imagem de teste (`OPTIMUS_KTEST_DEBUG`) a serial faz as vezes do registro.
- Para os serviços de ferramenta: o hash sai de `policyd::args_hash` sobre o corpo copiado da mensagem, e a ação usa essa mesma cópia. `caller` é o badge que chegou na mensagem. O resgate leva um prazo, e sem resposta a ação não acontece. `services/polcli/src/ferramenta.rs` mostra o caminho inteiro.
- O aceite roda em `cargo xtask test policyd` (e em `virtio` e `all`): o pedinte hostil com a Faixa, sem ela e sem o `policyd`, com a conta de quantas vezes a ferramenta executou.

## Notas de implementação (T-836, `auditd`, 2026-12-26)

- A cadeia, as épocas e a conferência estão em `services/auditd/src/lib.rs`, testadas no host; o formato do item, em `format.rs`. Um segmento (`/data/audit/eNNNNNNNNNNNN`) é uma época, e o selo dela é o último item. Todo item leva o hash do anterior, inclusive de um segmento para o outro.
- Contrato em `idl/optimus/audit.oidl`: só `append`. Quem gravou é o badge da mensagem, com o nome que o `svcmgr` dá; o registro leva ainda a hora (boot e UTC) da decisão. Nenhum método lê, apaga ou altera.
- A assinatura é `sign_audit` e `audit_key` do `Keyring@1.2`, atendidos só a quem o `svcmgr` chama de `auditd`. A chave Ed25519 sai da K_mestra do volume por HKDF (`optcrypt::keyring::audit_key`), e o `keyd` monta ele mesmo o que assina.
- Na abertura o `auditd` confere o log inteiro. Um item pela metade no fim (queda na escrita) é descartado; um fim adulterado fica no disco, e os registros seguem num segmento novo. Nos dois casos, e em qualquer outro defeito, o próprio log ganha um registro `audit.fault` e a serial, um `ALERTA`. O `auditd` não para de gravar por causa de um defeito antigo.
- **O que a conferência não pega:** o fim do log apagado sem nada depois (anti-rollback espera o TPM, M10) e, na época ainda aberta, quem reescreve registros e refaz os hashes.
- Sem o volume desbloqueado o `append` falha, e o `policyd` nega R2 e R3. Depois de um reinício do `keyd`, as épocas não fecham até o próximo boot (ele perde a chave-mestra); os registros continuam.
- No `policyd`, só o que não autoriza nada (R0, R1, negativas e uso indevido) espera na fila de 64 (`journal.rs`); o que passar disso é contado e anotado como `audit.lost`. Só a imagem de teste sem o `auditd` usa a serial no lugar dele.
- Falta: o `ai-exec` e o `fetchd` gravarem (quando chegarem à imagem) e uma ferramenta para o usuário ler e conferir o log. A conferência no boot cresce com o log.

## Notas de implementação (T-885, ações de quem executa, 2026-12-26)

- `Audit@1.1` acrescenta três vereditos para o que aconteceu depois da decisão: `Done`, `Failed` (o `reason` leva o erro do contrato da ferramenta mais um; zero sem código) e `Unknown` (o pedido saiu e não se sabe se a ação aconteceu).
- O `ai-exec` grava um registro por passo que chamou uma ferramenta; `calc.eval`, `ask_user`, `reader.extract` e `ui.show` não saem do AI Core e não têm registro de ação. O `fetchd` grava um por busca atendida, depois de responder.
- Os registros se ligam ao do `policyd` pelo hash dos argumentos. O resumo é fixo (`executado`, `falhou`, `sem resposta`): sem caminho, URL nem conteúdo.
- Nada disso autoriza efeito, então não bloqueia: sem o `auditd`, os registros esperam numa fila de até 64 em cada processo, e o que não couber é contado num registro `audit.lost`. A fila se perde se o processo cai. Sem resposta em 10 s o registro é mandado de novo, e pode ficar repetido (mesmo instante e hash).
- **Visto sob emulação (TCG):** um `append` leva de 0,6 a mais de 3 s. Com o `auditd` no cenário `web`, o prazo de 3 s do `policyd` estourou e negou um passo R2. O cenário segue sem o `auditd`; o `fetchd` gravando nele foi conferido em execuções manuais desse cenário.
- Desde a T-892, o "desfazer" do usuário (ADR 0083) também grava um registro, com a ferramenta `files.undo` e o hash do número do snapshot. Não há registro do `policyd` com o mesmo hash: não é um passo de plano.

## Notas de implementação (T-863, ataques, 2026-12-27)

- `cargo xtask test ataque` roda contra os serviços de verdade um `ai-exec` tomado (`services/polcli/src/invasor.rs`) e um modelo dominado (`ai/oie-roteiro/roteiro-ataque.txt`). O que esta ADR garante se manteve: nenhuma ação R3 sem o sim do usuário, com os argumentos à vista, e o resumo não se deixa imitar por um nome de arquivo.
- **O que não se sustentou:** "o dano fica no que é reversível". Quatro caminhos perdem um arquivo sem a Faixa dizer o nome dele:
  1. trocar o conteúdo por nada (R2) e pedir oito snapshots, que expulsam o que o guardava;
  2. chamar `Files.undo`, que não pede autorização e desfaz também o que o usuário fez depois;
  3. trocar o conteúdo por nada e esquecer um item da memória (R2), que descarta os snapshots;
  4. pôr outro arquivo, com dois `files.move` (R2), no nome que o usuário confirmou apagar.
- A ADR 0100 fecha os quatro (itens 1 a 3), e o cenário os exige como `invasor: negado:`.
- Um arquivo gravado pelo usuário tem a origem `USER`, sem `LOCAL`, e por isso o texto dele numa URL não levava o aviso "a URL leva dados seus". O item 4 da ADR 0100 o põe na leitura.

## Notas de implementação (T-863, ADR 0100, item 3, 2026-12-27)

- O `policyd` anota um caminho quando o serviço **resgata** a autorização, e não quando ela é dada: um `files.move` autorizado antes da pergunta e resgatado depois também conta.
- Contam o `files.move` (os dois caminhos) e também o `files.trash` e o `files.write`, que levam algo para a lixeira: o que já estava lá com o mesmo caminho vira `nome~N`. Por isso eles valem por toda a `.lixeira`, além do próprio caminho.
- A lista tem 64 entradas fixas (8,5 KiB). De cada caminho ficam os 118 primeiros bytes; dois mais compridos com esse começo igual contam como o mesmo, o que no máximo nega ou avisa a mais. Se a lista já perdeu uma entrada do período, tudo é tratado como mudado.
- O aviso ocupa espaço no resumo da Faixa. Com todas as origens e um nome comprido, `files.trust` pode não caber e ser negado (`NoDisplay`), como já acontecia com outros avisos.
- O `files.undo` (item 2) é R3 e muda a pasta inteira: um sim dado a uma pergunta de antes dele deixa de valer. Os nomes que ele traz de volta não levam o aviso, porque foi o usuário que os pediu. O hash da ação no `auditd` passa a ser o do pedido inteiro com `auth` em zero, como o das outras ferramentas.
