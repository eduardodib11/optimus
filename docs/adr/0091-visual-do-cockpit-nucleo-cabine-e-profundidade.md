# ADR 0091: Visual do Cockpit: núcleo detalhado, arranjo Cabine e cartões com profundidade

- Status: aceita (aprovada pelo Eduardo em 2026-12-24)
- Data: 2026-12-24
- Origem: pedido do Eduardo em 2026-12-24, para aproximar o Cockpit do protótipo "Optimus HUD" (o da ADR 0040); SDD v1.0, seções 11 e 15
- Emenda: ADR 0041 (itens 3, 4, 5 e 7) e ADR 0077 (itens 1 e 9)
- Relaciona-se com: ADR 0040 (substituída, e continua assim), 0047 (`DisplayDevice`), 0074 (`displayd` e Faixa), 0075 (`forge`), 0078 (SIMD), 0081 (`Chat@1`), 0085 (origem) e 0089 (`statd`)

## Contexto

O M7 entregou o Cockpit do SDD: esfera lisa, quatro anéis e painéis planos, em 640x480. O Eduardo comparou com o protótipo que tinha aprovado em outubro e quer aquele visual de volta: núcleo de cobre e aço, painéis flutuando em volta, profundidade e uma barra embaixo.

A ADR 0040 foi substituída por quatro motivos que continuam de pé, e esta ADR não os reabre:

1. Só o `displayd` desenha a Faixa de Confiança. A 0040 tinha um processo só, direto no vídeo.
2. Os painéis vêm da HUD Spec. A 0040 tinha janelas escritas à mão.
3. O design é original, "sem reproduzir elementos de marcas ou filmes" (SDD 11). A 0040 citava JARVIS e Optimus Prime.
4. Sem GPU, desfoque e 3D custam caro. O SDD só os prevê com GPU (11.5).

Nenhum deles impede moldura, profundidade ou painéis em volta do núcleo. O que falta é decidir como fazer isso dentro da pilha atual.

### O que foi medido

Uma maquete descartável, fora do repositório, desenhou a proposta com o próprio `forge`, as fontes da imagem e as cores do tema. Rodou num contêiner, em código escalar (sem vetorização), que é como os processos de usuário compilam. Para calibrar, o Repouso de hoje levou 4,3 ms nela, contra 3,6 a 4,4 ms no Optimus em KVM (`docs/aceite/m7.md`). Os tempos são só de desenho, sem a entrega pelo `displayd`.

| Cena | Tela inteira | Com raiz quadrada corrigida | Quadro de animação, já corrigido |
|---|---:|---:|---:|
| 640x480, só o núcleo | 66 ms | 35 ms | 1,7 ms |
| 1280x720, quatro painéis | 197 ms | 110 ms | 2,6 ms |
| 1920x1080, seis painéis | 506 ms | 245 ms | 7,3 ms |

- Quase todo o custo da tela inteira está nos gradientes radiais do fundo e da moldura, que não mudam de um quadro para o outro. Desenhados uma vez e guardados, saem da conta.
- `forge::isqrt` parte de um chute ruim. Com um chute melhor, os pixels são idênticos (conferido por soma de verificação nas quatro cenas) e a tela inteira sai perto de duas vezes mais rápido.
- A animação só refaz o miolo do núcleo. Um painel de 1080p leva perto de 6 ms.

Não foi medido: CPU fraca do perfil Lite, hardware real e a entrega em 1280x720 ou 1920x1080. O `virtio-gpu` hoje só tem o modo de 640x480.

## Decisão

1. **A pilha não muda.** `displayd`, `forge`, `holo`, `cockpit` e HUD Spec ficam como estão. Tudo desta ADR é desenhado pelo `cockpit`, dentro da superfície dele. Nenhum processo, papel de superfície ou capability novos.

2. **Núcleo.** A esfera do SDD continua no centro e ganha moldura. De fora para dentro:
   - moldura de cobre em quatro segmentos e aro de aço, com três degraus de sombra embaixo;
   - os quatro anéis de estado (segurança, rede, memória, processador), em 60 segmentos, para a quantidade se ler sem depender da cor;
   - régua de 60 marcas: os minutos da hora atual;
   - anel de atividade da IA;
   - esfera com meridianos e paralelos, que dão volume em 2D, sem perspectiva nem GPU.

   Regra: **cada anel mostra um dado**. Só a moldura é enfeite.

3. **Movimento quer dizer trabalho.** Os anéis de atividade giram e a esfera pulsa quando a IA ouve, pensa ou executa. Sem tarefa, só os meridianos giram, devagar, a 10 quadros por segundo, e param depois de 2 minutos sem entrada. Com pedido aberto na Faixa, tudo para. No Lite, o Repouso é parado e a atividade vai a até 10 quadros por segundo, porque o único núcleo é também o do modelo.

4. **Arranjo Cabine.** O Repouso, a Conversa e a Tarefa passam a mostrar painéis em volta do núcleo. O `cockpit` escolhe o arranjo pela área lógica, já contada a escala de acessibilidade:

   | Arranjo | Área lógica | Painéis | Atalhos |
   |---|---|---:|---:|
   | Compacto | menor que 1280x720 | nenhum; como hoje, com o núcleo novo | nenhum |
   | Cabine | a partir de 1280x720 | até 4 | até 4 |
   | Cabine ampla | a partir de 1920x1080 | até 6 | até 6 |

   Os lugares são fixos e podem cobrir a borda do núcleo, nunca a esfera nem a legenda. Não há janela livre nem arrasto (ADR 0074). O Foco, o Alerta e o Resgate não mudam.

5. **Todo painel é uma HUD Spec.** Nada de janela escrita à mão. Os painéis vêm de dois lugares:
   - **de fábrica:** specs dentro da imagem assinada ("Sistema", "Avisos", "Uso agora", "Processador e memória", "Rede"), lidas pelo mesmo validador e alimentadas pelo `Feed@1` do `statd`, que o `cockpit` já lê;
   - **do usuário:** specs que o `ai-exec` entregou e o usuário fixou. "Arquivos recentes" é deste tipo: o `cockpit` não ganha acesso a pasta nenhuma.

   Painel fixado conta no limite de 8 specs vivas da ADR 0077 e só sai quando o usuário o solta. No máximo 6 ficam fixados, então sempre sobram 2 para a IA. Os de fábrica não contam.

6. **O painel diz quem o fez.** O `cockpit` escreve no título "Sistema" ou "Feito pela IA", num lugar que a spec não alcança. Sem isso, um painel da IA com o título "Avisos" passaria por um de fábrica. As cores e formas da Faixa seguem fora do vocabulário da spec, e nenhum painel chega a menos de 16 px dela.

7. **Profundidade sem 3D.** Cada cartão tem três degraus sólidos deslocados (4, 8 e 12 px), título em cobre e um fio de luz no topo. O cartão sob o ponteiro avança. O balanço contínuo do protótipo fica de fora: refaria todos os painéis a cada quadro.

8. **Vidro sem desfoque.** A face do cartão tem opacidade de 84%. Com menos que isso, o texto secundário perde o contraste mínimo de 4,5:1 sobre a parte clara da esfera; com 84% fica em 4,7:1, e o principal em 8,9:1. Desfoque de verdade só com GPU (M12), como manda o SDD.

9. **Atalhos no lugar do dock.** A barra de baixo é a forma visual das "sugestões" do SDD (11.3).
   - Um atalho de fábrica ou fixado pelo usuário envia um pedido escrito pela Conversa (`Chat@1`) e passa pela política como qualquer outro. Não abre programa nem ganha permissão.
   - Uma sugestão **da IA** só preenche o campo da Conversa; o usuário lê e envia. Um clique direto daria origem `USER` a um texto que pode ter vindo de conteúdo externo (ADR 0085).
   - Navegador e Comunicações, do protótipo, não entram: esses programas não existem.

10. **Identidade própria.** Ficam o metal escuro, o ciano, o cobre e o aço. Saem o triângulo girando, o reator de centro branco, as citações a marcas e personagens e as fontes do protótipo. As fontes são as da ADR 0075.

11. **Tema.** Os `.tema` ganham as cores de cobre e aço, a opacidade do vidro e a profundidade. No alto contraste, a opacidade é 100%, a profundidade é zero e não há gradiente. Com redução de movimento, nada gira, e a atividade aparece por texto.

12. **Orçamentos.** Valem com o build da imagem, em KVM, no `cargo xtask bench-cockpit`:

    | | Lite, até 1280x720 | Básico em diante, 1920x1080 |
    |---|---:|---:|
    | Memória de `displayd` mais `cockpit` | 24 MiB (não muda) | 48 MiB (novo) |
    | Quadro de animação, desenho e entrega | 33,3 ms | 33,3 ms |
    | Troca de modo, desenho | 100 ms | 100 ms |
    | Processador no Repouso | 0% | até 10% de um núcleo |

    Uma superfície de 1920x1080 ocupa 7,7 MiB, e o `cockpit` usa duas cópias; com a parte fixa guardada são 23 MiB só de pixels. Por isso 1920x1080 não cabe no Lite. Máquina Lite com tela maior usa 1280x720. Se a troca de modo não couber em 100 ms, entra o SIMD do `forge` (ADR 0078), não um corte no orçamento.

## Diferenças em relação ao SDD

- O SDD (11.3) lista para o Repouso só esfera, anéis, relógio e sugestões. Esta ADR acrescenta painéis quando a tela comporta.
- O orçamento de 48 MiB é novo: o SDD só fixa o do Lite. Cabe nos 150 MiB em repouso do Básico (15.2).

## Alternativas consideradas

- **Trazer o protótipo como era (voltar à ADR 0040):** mais fiel ao desenho, mas quebra a Faixa de Confiança, tem janelas à mão e copia elementos que o SDD proíbe. Rejeitada.
- **Só o núcleo e os cartões novos, sem painéis em volta:** menos trabalho e não emenda o Repouso, mas a tela grande continua vazia, que é a maior diferença para o protótipo. Rejeitada pelo Eduardo, que aprovou a proposta inteira.
- **Esperar a GPU do M12:** teria desfoque real. Rejeitada: a maquete mostra que o resto cabe em software.
- **Núcleo como imagem pronta na imagem do sistema:** desenho barato, mas uma imagem por tamanho e por tema, e os anéis são dados. Rejeitada.
- **Janelas livres, com arrasto:** pertencem ao `displayd` e pedem regras de foco e sobreposição (ADR 0074). Ficam para quando houver programas.

## Consequências

- Trilha própria de tarefas, em paralelo ao M8 e sem bloquear o fechamento dele (`docs/backlog/m8.md`):

  | Tarefa | O que é | Depende de |
  |---|---|---|
  | T-871 | `forge`: raiz quadrada e setor de anel; parte fixa guardada | - |
  | T-872 | `virtio-gpu` e `displayd` em 1280x720 e 1920x1080 | - |
  | T-873 | Chaves novas do tema, nos três temas | - |
  | T-874 | Núcleo novo, já no arranjo Compacto | T-871, T-873 |
  | T-875 | Cartões com profundidade e marca de quem fez | T-873, T-847 |
  | T-876 | Arranjo Cabine e specs de fábrica | T-872, T-874, T-875, T-819 |
  | T-877 | Atalhos e painéis fixados | T-876, T-846 |
  | T-878 | Movimento, parada por inatividade e gates do `bench-cockpit` | T-874, T-876 |

- A T-874 já muda a tela de 640x480, sem esperar o modo de vídeo novo.
- T-819, T-846 e T-847 (M8) mexem no mesmo `services/cockpit`; as desta lista entram depois delas onde há dependência.
- As imagens de referência e a base do `bench-cockpit` mudam e precisam ser aceitas de novo.
- Mais código no `cockpit`, que não é TCB. O `displayd` só ganha tamanhos de tela.
- Qualquer mudança no que está acima exige ADR nova.

## Decisões aprovadas

1. Núcleo com moldura, em que cada anel mostra um dado e o movimento indica trabalho da IA.
2. Painéis em volta do núcleo em telas a partir de 1280x720, todos por HUD Spec, com a marca de quem os fez.
3. Atalhos que viram pedidos na Conversa, no lugar do dock.
4. Vidro sem desfoque e profundidade em degraus até haver GPU.
5. Orçamento de 48 MiB para 1920x1080 a partir do perfil Básico.

## Notas da implementação (T-877)

- **Sugestão da IA.** O item 9 não dizia por onde ela chega. Entrou como `Hud.sugerir(texto)` (`hud.oidl` 1.1): tudo o que vem pelo `Hud@1` é da IA, e a barra só o usa para preencher o campo. O texto tem até 80 caracteres, numa linha, só com letras e sinais que a fonte mostra, para o usuário ler tudo antes de enviar. Nenhum serviço da imagem gera sugestões ainda; o teste usa o `hudcli`.
- **Teclado.** F8 fixa ou solta a spec na Tarefa; no Repouso e na Conversa, fixa como atalho o pedido do campo (ou o último) e larga o que está com o foco. Tab leva o foco aos botões. O Enter que aciona um botão não envia o campo enquanto não for solto.
- **Lugares.** Os fixados ocupam primeiro o canto livre da ampla e depois os lugares de fábrica; "Sistema" e "Avisos" cedem por último. No arranjo de 4, com mais de 4 fixados aparecem os 4 últimos.
- **Fixado.** `fechar` de um fixado é aceito sem efeito, e uma spec nova com o mesmo `id` atualiza o conteúdo sem mudar de modo. Perguntas do `ai-exec` não se fixam. Atalhos e fixados valem até o `cockpit` reiniciar.

## Notas da implementação (T-893)

- **Quadro de animação.** Os 33,3 ms do item 12 cobram o desenho e a entrega, sem a espera pela vez do `displayd`. Ele compõe a cada 33,3 ms no máximo, e um quadro apresentado logo depois de outra composição (o cursor, por exemplo) espera até um período inteiro. O `bench-cockpit` soma o pior desenho à menor entrega.
