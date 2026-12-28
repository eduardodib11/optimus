# ADR 0103: apagar e gravar na memória pedem a Faixa

- Status: aceita (Eduardo, 2026-12-28)
- Data: 2026-12-28
- Origem: T-896, achado na T-867 (modelo de ameaças, I16 e I17)
- Relaciona-se com: ADR 0085 (altera o item 10), 0086, 0087 (cumpre o item 5 na base de confiança), 0098 (altera o item 2)

## Contexto

Com o `ai-exec` tomado, ele apagava conversas (`memory.forget`, `memory.retention`, R2) mentindo as etiquetas, e gravava no perfil (`memory.save`, R1) sem autorização nenhuma. Apagar não tem volta, e o item de perfil volta limpo ao planejador em todo boot. A pergunta que o usuário via era a do `cockpit`, fora da base de confiança.

## Decisão

1. `memory.save`, `memory.forget` e `memory.retention` passam a **R3**. As classes são fixas no código do `policyd`, então a pergunta é sempre dele, na Faixa de Confiança.
2. `save` ganha o parâmetro `auth` (`optimus.memory` 1.2), e o `ai-memory` o resgata no `policyd`, como o `forget`.
3. A Faixa diz o que vai acontecer:
   - `Lembrar: "<texto>".` O texto aparece **inteiro**, ou o passo é negado.
   - `Esquecer de vez o item N da memória.`
   - `Guardar as conversas por N dias. O que for mais antigo se apaga.`
4. O registro de auditoria do `save` diz só "Guardar um item no perfil.", sem o texto.
5. O usuário responde uma vez: saem as perguntas do `cockpit` para o `save` e o prazo. Se o prazo novo apaga conversas, o cartão diz quantas e que as ações da IA nos arquivos deixam de poder ser desfeitas. Prazo igual ao de hoje não pergunta nada.
6. `memory.recording` (pausar) continua R2, com a pergunta no `cockpit`: não apaga nem grava.

## Alternativas consideradas

- **Deixar como risco aceito:** nada muda, mas um `ai-exec` tomado apaga e planta memória sem o usuário saber.
- **R3 só para apagar:** fecha I16 e deixa I17, que é o que dura.
- **Mostrar o texto do perfil encurtado:** o usuário confirmaria o que não leu.

## Consequências

- Um item de perfil fica limitado ao que cabe na Faixa: cerca de 100 caracteres. Um texto maior é negado, e o usuário pede de novo com menos palavras.
- Estas três ações entram nos tetos de perguntas (3 por pedido, 20 por hora) e não rodam sem tela.
- O `policyd` não sabe quantas conversas um prazo apaga: a contagem continua no cartão, fora da base de confiança. A Faixa mostra o número de dias.
- A Faixa mostra o número do item esquecido, não o texto dele.
- Riscos que ficam: `Memory.record` (a conversa, que não é ferramenta) ainda deixa um `ai-exec` tomado gravar conversas falsas que o `Recall@1` devolve sem `EXTERNAL`; e pausar a gravação segue R2.
