# ADR 0077: HUD Spec: esquema, componentes da v1 e tokens de capability de leitura

- Status: aceita (aprovada pelo Eduardo em 2026-12-22)
- Data: 2026-12-22
- Origem: backlog do M7, T-704 (SDD v1.0, seções 4.2, 11.3 e 11.4)
- Emendada por: ADR 0091 (itens 1 e 9)
- Relaciona-se com: ADR 0019 (separação da IA), 0020 (OPS), 0023 (UI declarativa), 0025 (alvos soft-float), 0041 (Cockpit, itens 4 e 9), 0074 (`displayd`), 0075 (`forge`)

## Contexto

A ADR 0023 decidiu que a IA descreve painéis em HUD Spec, JSON validado por esquema, nunca código, com um catálogo fechado de componentes, dados por tokens de capability de leitura e ações de formulário como pedidos novos ao `ai-exec`. Falta o formato concreto: a forma do documento, o que cada componente aceita, os limites, como um token vira dado e o que o validador recusa.

O validador lê texto escrito por um modelo que pode ter sido manipulado por injeção de prompt. Ele é parser de entrada hostil, como o de certificados.

## Decisão

1. **Onde roda.** O `cockpit` recebe, valida e renderiza a HUD Spec; o `displayd` nunca a vê (ADR 0074, item 1). No M7 quem manda a spec é um serviço de teste; do M8 em diante, o `ai-exec`, ao fim de um pedido (SDD 4.2, passo 6). O `ai-planner` e o `ai-reader` nunca falam com o `cockpit` diretamente.
2. **Documento.** Um objeto JSON (RFC 8259) em UTF-8 com `"hud": 1` (versão do esquema), `id` (até 64 caracteres), `titulo`, `layout` (`coluna`, `linha` ou `grade`) e `paineis`, uma lista de componentes. Cada componente tem `tipo`, um `id` opcional e os campos do seu tipo. Campo desconhecido, tipo desconhecido, versão desconhecida ou chave repetida recusam a spec inteira: nada é desenhado pela metade.
3. **Parser e limites.** JSON próprio, sem alocação recursiva e sem ponto flutuante (ADR 0025): número é inteiro de 64 bits ou decimal com até 18 dígitos e expoente limitado, guardado como mantissa e escala. Limites: 64 KiB por spec, profundidade 8, 32 painéis, 4 KiB por texto, 16 KiB por bloco de markdown, 64 colunas e 1000 linhas por tabela, 8 séries e 2000 pontos por gráfico. Passar de qualquer limite recusa a spec.
4. **Componentes da v1**, os de 11.4, cada um com campos fechados:
   - `text` (texto puro, tamanho por nível semântico) e `markdown` (subconjunto do CommonMark: títulos, ênfase, listas, citação, código e tabelas; link aparece como texto, sem navegação, e imagem em markdown não existe);
   - `table`, `list`, `metric` (valor, unidade, variação) e `progress` (fração ou indeterminado);
   - `chart` do tipo `linha`, `barras` ou `area`, calculado em ponto fixo;
   - `timeline` (eventos com hora e texto) e `file-grid` (entradas de um token de diretório);
   - `form` com campos `texto`, `numero`, `escolha`, `marca` e `data`, e um botão de envio;
   - `image` e `media`, só por token (item 6).
   O `map` fica para depois da v1, como manda o SDD.
5. **Estilo semântico, nunca cor.** A spec não escolhe cor, fonte, posição em pixels nem tamanho absoluto. Ela escolhe ênfase (`normal`, `sucesso`, `aviso`, `perigo`) e nível de texto; o tema (ADR 0041, item 5) traduz isso. As cores e formas da Faixa de Confiança e do modo Alerta não existem no vocabulário da spec, então um painel não consegue imitá-las.
6. **Tokens de leitura.** Dados que não são texto curto chegam por token, nunca embutidos pela IA. Junto com a spec, quem a manda entrega até 16 capabilities de leitura, e a spec se refere a elas por nome local (`"fonte": "t1"`). Na v1 há dois tipos: `instantaneo`, um `MemoryObject` só leitura com uma tabela, série ou imagem num formato binário fixo (cabeçalho, colunas, linhas; imagem já decodificada em `ARGB8888`), e `fluxo`, um endpoint de `optimus.hud.Feed@1` com `ler(cursor)`, só leitura, para dados que mudam (os anéis de CPU, RAM, rede e segurança do Repouso). O `cockpit` não decodifica PNG nem JPEG na v1: quem decodifica é o provedor, fora dele. Token que falta ou de tipo errado vira um painel de erro, não falha da spec.
7. **Quem dá os tokens.** O `ai-exec` obtém cada capability de leitura sob política (`policyd`) e a entrega ao `cockpit`; a IA só escreve o nome. No M7, os provedores são locais: um `fluxo` de estado do sistema (CPU, RAM, rede, segurança e o indicador "isolamento de DMA ausente" do M4) e `instantaneos` do serviço de teste. Nenhum componente abre conexão de rede (ADR 0041, item 9).
8. **Ações.** Enviar um `form` gera um pedido novo ao `ai-exec` com o `id` da spec, o `id` do formulário e os valores digitados, tipados pelo esquema. O pedido passa pela política como qualquer outro, e uma ação R3 pede confirmação na Faixa (ADR 0074, item 6). O `cockpit` nunca chama outro serviço por causa de um formulário. `media` na v1 mostra o quadro de capa e os controles, que também viram pedidos; tocar áudio e vídeo depende do `audiod`, fora do M7.
9. **Ciclo de vida.** Cada spec tem `id`; uma spec nova com o mesmo `id` substitui a anterior (é assim que a IA atualiza um painel), e `fechar(id)` a remove. O `cockpit` guarda no máximo 8 specs vivas; a mais antiga sai primeiro.
10. **Esquema versionado no repositório.** O esquema fica em `docs/spec/hud-spec.md`, com exemplos válidos e malformados que viram testes (T-717). O fuzz do validador (T-742) começa desses exemplos. Componente ou campo novo exige mudar o esquema, o `cockpit` e a versão `hud`, com revisão (ADR 0023).

## Alternativas consideradas

- **Formato binário (OIDL) em vez de JSON:** mais fácil de validar, mas o SDD pede JSON validado por esquema, e é o que um modelo escreve com mais acerto. Rejeitada; o limite de tamanho e o parser estrito compensam.
- **JSON Schema genérico interpretado em tempo de execução:** um interpretador de esquema é mais código hostil no `cockpit`. Rejeitada: o esquema é fixo no código e documentado em `docs/spec/`.
- **Cores livres na spec:** dá mais expressão à IA, mas abre caminho para imitar a Faixa e os alertas. Rejeitada.
- **Imagem por URL:** obrigaria o `cockpit` a falar com a rede. Rejeitada pela ADR 0041, item 9.
- **Decodificar PNG no `cockpit`:** mais um parser hostil num processo que vê tudo o que está na tela. Fica para ADR própria, num processo isolado.

## Consequências

- Novas crates: o parser JSON estrito e o validador de HUD Spec (nomes na T-717), ambos com `#![forbid(unsafe_code)]` e alvo de fuzz.
- `idl/optimus/` ganha `hud.oidl` (`Feed@1` e a entrega de spec ao `cockpit`) na T-717.
- Sem o `ai-exec`, o M7 exercita a HUD Spec com o serviço de teste e os dados locais; o caminho completo da IA chega no M8.
- Qualquer mudança no que está acima exige ADR nova.

## Decisões aprovadas

1. JSON estrito, com limites fixos, sem ponto flutuante; qualquer erro recusa a spec inteira.
2. Os doze componentes da v1 com campos fechados e estilo só semântico, sem cor livre.
3. Tokens `instantaneo` e `fluxo`, entregues pelo `ai-exec` sob política; nada de URL nem decodificador de imagem no `cockpit`.
4. Formulário vira pedido ao `ai-exec`, nunca chamada direta.
