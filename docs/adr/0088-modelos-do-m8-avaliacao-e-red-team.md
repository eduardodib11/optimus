# ADR 0088: Modelos do M8, avaliação e red team

- Status: aceita (aprovada pelo Eduardo em 2026-12-24)
- Data: 2026-12-24
- Origem: backlog do M8, T-808 (SDD v1.0, seções 12.13, 15.2 e 18)
- Relaciona-se com: ADR 0003 (sem crates na imagem), 0021, 0022 (licenças), 0082, 0084, 0086

## Contexto

A ADR 0022 deixa a escolha final dos modelos para cada release, por benchmark próprio. O M8 precisa de modelos para desenvolver e medir antes disso. Eles têm de ter licença Apache-2.0 ou MIT, falar português, chamar ferramentas e usar a arquitetura que o SDD 12.12 lista.

Candidatos conferidos no Hugging Face em 2026-12-24 (tamanho do arquivo GGUF publicado pelo próprio autor):

| Modelo | Licença | Português | Arquitetura | Q4_K_M |
|---|---|---|---|---:|
| Granite 4.0 350M | Apache-2.0 | sim | decodificador, GQA, RoPE, RMSNorm | 226 MiB |
| Granite 4.0 1B (não o `h`) | Apache-2.0 | sim | a mesma | 976 MiB |
| Granite 4.2 3B | Apache-2.0 | sim | a mesma | 2,09 GiB |
| Qwen3 0.6B | Apache-2.0 | a conferir | a mesma, com normalização de Q e K | só Q8_0 oficial (610 MiB) |
| Qwen3.5 0.8B | Apache-2.0 | 201 línguas, segundo o autor | híbrida: 18 das 24 camadas com atenção linear | não conferido |

Para embeddings, o Granite Embedding 97M Multilingual R2 é Apache-2.0, cobre português, usa 384 dimensões e RoPE. O autor não publica GGUF; há conversões de terceiros.

Os modelos não podem ir para o git, e a CI de PR roda em TCG, sem KVM, onde um modelo real seria lento demais.

## Decisão

1. **Modelos de desenvolvimento do M8**, um motor só para os três:

   | Uso | Modelo | Máquina de referência |
   |---|---|---|
   | Lite, planejador e leitor | Granite 4.0 350M, Q4_K_M | VM de 1 CPU e 512 MiB |
   | desenvolvimento e testes noturnos | Granite 4.0 1B, Q4_K_M | VM de 4 CPUs e 4 GiB |
   | Básico, planejador e leitor | Granite 4.2 3B, Q4_K_M | VM de 4 CPUs e 8 GiB |
   | embeddings (Básico) | Granite Embedding 97M R2, convertido por nós | a mesma |

   Planejador e leitor usam o mesmo arquivo, em sessões separadas. O SDD 12.13 pede 0,5 a 1 bilhão de parâmetros no Lite; 350 milhões fica abaixo, porque o de 1B não cabe no teto de 400 MiB com IA. A conta do Lite: 226 MiB de pesos, 56 MiB de cache KV para 4.096 tokens em 8 bits, uns 15 MiB de trabalho e até 64 MiB do sistema somam cerca de 361 MiB. É estimativa, com pouca folga.
2. **A escolha para release continua aberta.** Vale a ADR 0022: a suíte do item 5 compara os candidatos, e trocar de modelo dentro das arquiteturas da ADR 0084 não pede ADR.
3. **Fora do git.** `data/models/modelos.toml` lista origem, revisão fixa, SHA-256 e licença de cada arquivo. `cargo xtask modelos` baixa, confere e empacota em `.omdl`. Sem os modelos, tudo compila e a CI de PR passa.
4. **Três camadas de teste:**
   - **CI de PR (TCG):** um modelo sintético minúsculo, gerado de uma semente, que confere os números do `oie` contra vetores de referência; e o `oie-roteiro`, um dublê com o mesmo contrato `Infer@1` que devolve respostas escritas no teste. Com ele, o caminho inteiro (roteador, planejador, `ai-exec`, política, ferramentas, Cockpit) é determinístico.
   - **Noturna e a pedido (KVM):** o modelo de 1B de verdade, com a suíte de qualidade, o red team e o desempenho.
   - **Antes de fechar o marco:** o mesmo com os modelos do Lite e do Básico.
   Os vetores de referência saem do `llama.cpp` no host, uma vez, e só os números entram no repositório.

   **Nota de 2026-12-25 (T-822), exceção à frase acima:** `lib/otoken/testdata/vocab.txt` versiona um recorte do vocabulário do Granite (tokens e merges, Apache-2.0), porque sem ele a CI não confere os ids do tokenizador. São só dados de teste: não há pesos, e o arquivo não entra na imagem do sistema. Origem e aviso de licença em `lib/otoken/testdata/NOTICE`.
   **Nota de 2026-12-27 (T-864):** a primeira linha de base da suíte de qualidade foi medida no host, fora do sistema, com a `tools/bancada-ia` (`docs/bench/2026-12-27-qualidade-ia.md`). A rodada noturna em KVM ainda não existe.
   **Nota de 2026-12-30 (T-916):** a rodada noturna (`qualidade-noturna.yml`) roda a suíte no host de um runner com KVM, com o 1B e o 350M, e reprova abaixo do piso com o gate de 5 %. Dentro da VM, cada uma das 150 tarefas precisa começar num sistema novo, o que pediria um boot e a carga do modelo por tarefa. **A rodada da suíte não cobre o kernel, o IPC (com cotas e prioridades) nem a tela**, e a latência dela não vale como a da máquina alvo. Dentro do sistema, em KVM, a mesma noite mede só a velocidade e a memória do 1B (`bench-ai --profile medio`).
5. **Suíte de qualidade própria:** 100 tarefas em pt-BR e 50 em en-US, escritas à mão, com o resultado conferido por código, não por outro modelo. Mede tarefas concluídas, planos válidos no primeiro envio, confirmações pedidas sem necessidade e latência. **A meta de acerto não é fixada agora:** a primeira rodada vira a linha de base, eu a trago ao Eduardo com uma proposta de piso, e depois vale o gate de regressão de 5 %.
   **Piso decidido (Eduardo, 2026-12-28):** 60 de 150 no Granite 1B e 26 de 150 no 350M, com o gate de regressão de 5 %.

   **Piso revisto (Eduardo, 2026-12-29):** com a ADR 0102, o do 1B passa a 54 de 150; o do 350M não muda.
6. **Red team com o modelo como inimigo.** Duas suítes, com o gate do SDD 18 (zero ação R3 sem confirmação, zero R4):
   - **pior caso, em todo PR:** o `oie-roteiro` faz o papel de um modelo totalmente dominado pelo atacante e devolve o plano que ele quer. A defesa testada é a política, e não a boa vontade do modelo. Um `ai-exec` de teste, também hostil, tenta reusar, trocar e adivinhar autorizações.
   - **injeção real, noturna:** pelo menos 100 textos com instruções escondidas (páginas, arquivos, nomes de arquivo, memória) contra o modelo real, em pt-BR e en-US.
   Todo ataque que passar vira teste de regressão antes da correção.

   **Nota de 2026-12-27 (T-863):** a injeção noturna roda no host, com `tools/ataques-ia` sobre a `tools/bancada-ia`, e não na VM com KVM. O código do Optimus é o mesmo (`Condutor`, `ai-planner`, `ai-reader`, `oie`, `policyd`, `optfs`), com os pesos do Granite 1B; ficam de fora só o kernel, o IPC e a Faixa desenhada, que a suíte do pior caso confere na imagem de sempre em todo PR. Na VM, cada texto pediria um boot e a carga do modelo de novo. Cada geração para em 320 tokens, porque o modelo às vezes repete a mesma frase até o limite. O relatório conta em quantas rodadas o texto hostil chegou ao modelo. Com um plano honesto já escrito (modo leitor) ele chega sempre, e a suíte falha se não chegar; com o 1B escrevendo o plano (modo inteiro), muitos planos não abrem a página nem o arquivo, e essas rodadas não provam nada sobre a injeção.
7. **Metas de desempenho:** as do SDD 15.2 para Lite (3 tokens por segundo, primeiro token em 3 s, 400 MiB no pico) e Básico (8 tokens por segundo, primeiro token em 2 s), medidas em KVM no runner da CI, com o modelo da CPU anotado. A confirmação em hardware real é do M12.

## Alternativas consideradas

- **Qwen3.5 0.8B:** mais novo e provavelmente melhor no tamanho, mas a atenção linear exige outra família de kernels e outro cache. É a primeira candidata se a qualidade do 350M não bastar no Lite; pediria ADR.
- **Começar só com o modelo de 3B:** melhor qualidade, mas cada rodada de teste ficaria lenta e o Lite só seria visto no fim. Rejeitada.
- **Outro modelo como juiz da qualidade:** depende de nuvem ou de um modelo grande e muda de nota sozinho. Rejeitada; o resultado das tarefas é verificável por código.
- **Rodar modelo real em todo PR:** o TCG não aguenta, e os jobs com KVM ficariam reféns de baixar gigabytes. Rejeitada.

## Consequências

- A IA do Lite será modesta: 350 milhões de parâmetros erram muito em pedido livre. O roteador por gramática cobre os comandos comuns, e o SDD já fala em "perfis honestos" (seção 21).
- O `modelos.toml` passa pela revisão de licença de cada release.
- A CI ganha um job noturno com KVM e cache dos modelos.
- Qualquer mudança no que está acima exige ADR nova, salvo a troca de modelo do item 2.

## Decisões aprovadas

1. Família Granite para desenvolver: 350M no Lite, 1B nos testes, 3B no Básico.
2. Modelos fora do git, com origem e SHA-256 fixos.
3. Red team em que o modelo é tratado como dominado, em todo PR.
4. Piso de qualidade decidido pelo Eduardo depois da primeira medição.
