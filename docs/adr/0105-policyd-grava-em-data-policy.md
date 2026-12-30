# ADR 0105: o `policyd` grava em `/data/policy` depois da confirmação na Faixa

- Status: aceita (aprovada pelo Eduardo em 2026-12-30)
- Data: 2026-12-30
- Origem: T-917; pendência da T-883
- Relaciona-se com: ADR 0086 (item 6), 0090 (item 5), 0099 (item 1)

## Contexto

A ADR 0086, item 6, diz que a IA pode propor uma regra, que só entra depois de confirmação física. A ADR 0090, item 5, diz que o domínio confirmado entra na lista do usuário. Nada grava isso: a ADR 0099, item 1, deu ao `policyd` a pasta só para leitura, e toda `web.fetch` pergunta de novo, mesmo para um site já aceito.

## Decisão

1. **Acesso.** O `policyd` passa a pedir `fs:dir:/data/policy:rw`. Isto substitui o item 1 da ADR 0099.
2. **Só acrescenta.** Cada gravação é uma única escrita no fim do arquivo, que o `optfs` confirma inteira ou não faz. O `policyd` nunca encurta, renomeia ou apaga, então a queda no meio não deixa uma política mais fraca.
3. **Domínio.** Quando o usuário aceita na Faixa uma `web.fetch` de um domínio que não está em `known_domains`, o `policyd` acrescenta `known_domains <domínio>` a `listas`. O resumo da Faixa diz que o domínio fica na lista. Se a gravação falha, a busca segue e a próxima pergunta outra vez.
4. **Regra proposta.** `Policy@1.propose(request, rule)` (contrato 1.1) pede para acrescentar **uma** regra a `regras.opl`:
   - só `confirm`; uma regra `deny` é recusada, porque ainda não há como apagar uma regra por dentro do sistema;
   - sem comentário, e o texto inteiro tem de caber no resumo da Faixa, senão é negada;
   - o arquivo com a regra nova tem de compilar, conferido antes de perguntar;
   - pede confirmação física, conta nos tetos de confirmações e é auditada como `policy.propose`;
   - se o usuário aceita e a gravação falha, `status` devolve `NotSaved`.
5. **Quando grava.** Só dentro do `status` do `ai-exec`, antes de responder. Nessa hora o único que chama o `optfs` para agir espera o `policyd`, então o `optfs` não está esperando um resgate.

## Alternativas consideradas

- **Outro processo grava:** o `policyd` seguiria só lendo, mas o outro precisaria de uma prova de que houve a confirmação. É mais um serviço e um contrato para o mesmo efeito.
- **Aceitar regra `deny` proposta:** é mais útil ("nunca apague arquivos"), mas um sim por engano bloquearia a ação para sempre. Pode voltar quando houver um jeito de apagar regras.
- **Reescrever o arquivo inteiro:** exigiria trocar um arquivo por outro de uma vez, que o `Directory` não faz.

## Consequências

- Um `policyd` tomado passa a poder gravar na própria política. Ele já decide tudo, então não ganha poder sobre a sessão, mas o estrago passaria a sobreviver ao reinício.
- Apagar uma regra ou um domínio continua sem tela. Fica para o app Configurações (M10).
- O modelo ainda não ganha uma ferramenta para propor regras: nada no sistema chama `propose` fora dos testes. Essa ferramenta muda o prompt do planejador e o piso de qualidade, e é tarefa à parte.

## Notas de implementação (T-917, 2026-12-30)

- O domínio não é guardado quando a URL leva dado `LOCAL`: a frase a mais na Faixa esconderia parte do que sairia da máquina. Também não, se `listas` não carrega, está cheia ou a frase não cabe.
- Para quem lê o registro, o resumo da `web.fetch` não muda; a proposta de regra leva o texto dela.
- A regra proposta não pode ter `«` nem `»`, que a delimitam na Faixa, nem espaços que a Faixa juntaria.
- O aceite está nos testes de host do `policyd`, no `arquivista` (`cargo xtask test fs`) e no cenário `web`, em que o site continua aceito depois de o `policyd` reiniciar.
