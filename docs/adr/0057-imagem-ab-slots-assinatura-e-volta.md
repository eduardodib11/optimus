# ADR 0057: Imagem A/B: formato, escolha do slot, confirmação e volta

- Status: aceita (Eduardo, 2026-12-30, os seis itens do fim)
- Data: 2026-12-30
- Origem: T-530 (SDD v1.0, seções 5.1, 5.3, 5.5, 9.1, 9.2, 12.5, 13.3 e 14.5; RF-12, RF-13 e RNF-06); adiada do M5 e pedida pelo Eduardo em 2026-12-30
- Relaciona-se com: ADR 0005 (`optboot`), 0015 (altera o item 1 da decisão), 0018 (assinatura dupla), 0034 (`svcmgr`), 0052 (OptFS no modo hash), 0056 (item 1, cumpre a regra do slot ativo), 0066 (item 2), 0074 (Faixa), 0081 (item 10, tira a imagem A/B do M10), 0083 (`models`), 0096 (bootfs)

## Contexto

A ADR 0015 decidiu os princípios: dois slots, imagem só de leitura com Merkle e assinatura dupla, volta automática depois de três falhas e `rescue` se os dois slots falharem. Falta o formato, onde fica cada estado e quem faz o quê.

Conferido no código em 2026-12-30:

- O `optboot` lê `okernel.elf`, `bootfs.obfs` e `cmdline.txt` de uma pasta fixa da ESP, sem assinatura. O BLAKE3 do bootfs vem do próprio arquivo, então pega defeito, não adulteração.
- O sistema inteiro mora no bootfs, uns 12 MiB que ficam na RAM enquanto a máquina roda. `sys-a` e `sys-b` existem no disco de teste, vazias.
- O OptFS no modo hash, só de leitura, já existe e já roda: é o volume `models` (ADR 0083, item 8).
- A `optcrypt` tem Ed25519 e SHA-3, mas não ML-DSA-65.
- Nada no sistema fala com a UEFI depois do boot, nem com o TPM.
- Todo boot normal termina sozinho: o `svcmgr` supervisiona por 6 s e desliga em ordem (`SUPERVISE_NS`), e nenhum serviço pode pedir para reiniciar a máquina. Uma imagem de verdade precisa das duas coisas.
- Não existe `updated` nem `rescue`.

## Decisão

### Disco e formato

1. **Um slot é uma partição inteira.** `sys-a` e `sys-b` guardam o manifesto, o kernel, o bootfs e o volume do sistema. A ESP fica só com o `optboot`, e nada a escreve com o sistema no ar. **Desvio do SDD 5.1 e 9.1 e da ADR 0015**, que põem kernel e bootfs na ESP. Com eles lá, o `updated` precisaria escrever FAT32 na mesma partição do slot em uso e do `optboot`, e o `storaged` não teria como proteger um slot do outro.
2. **`.osi` é o conteúdo da partição, byte a byte:**

   | Blocos de 4 KiB | Conteúdo |
   |---|---|
   | 0 | manifesto |
   | 1 | assinaturas do bloco 0: Ed25519 (64 bytes) e ML-DSA-65 (3309 bytes) |
   | 2 a 15 | zeros, reservados |
   | 16 em diante | kernel e, alinhado a 4 KiB, o bootfs |
   | alinhado a 1 MiB | volume do sistema, OptFS no modo hash (ADR 0052) |

   O manifesto leva: versão do formato, arquitetura, versão da imagem (`AAAA.N`), **contador de segurança**, menor versão de `optboot` aceita, linha de comando do kernel, tamanho total, e posição, tamanho e SHA-256 do kernel, do bootfs e do superbloco do volume. O superbloco aponta a raiz da árvore, então o SHA-256 dele é a raiz de Merkle da ADR 0015. Campo reservado diferente de zero recusa a imagem.
3. **Assinatura dupla desde já** (ADR 0018): as duas precisam valer. O verificador de ML-DSA-65 entra na `optcrypt`, conferido com os vetores do NIST. As chaves públicas são compiladas no `optboot` e no `updated`. Até o M10 elas são **de teste**, com a parte privada no repositório, como a do `.omdl`: a imagem não serve para distribuir.

### Boot

4. **O `optboot` procura os slots no disco de onde ele mesmo veio**, confere manifesto, assinaturas e SHA-256 do kernel e do bootfs, e só então os usa. Slot que não confere não é tentado de novo.
5. **O estado fica numa variável UEFI que só o `optboot` alcança** (não volátil, sem acesso em tempo de execução): slot ativo, número do boot, falhas seguidas de cada slot, SHA-256 do manifesto já confirmado em cada um e o menor contador de segurança aceito. O kernel não chama a UEFI. Rodar código do firmware dentro do kernel só para mudar uma variável daria a ele poder total com o sistema no ar.
6. **O sistema fala com o próximo boot por uma partição nova, `boot`, de 1 MiB**, com dois registros alternados, número de sequência e SHA-256, para um corte de energia nunca deixar um registro pela metade valendo. **Partição a mais que o SDD 9.1.** Só há dois recados: "o boot número N deu certo" e "troque para o slot X, cujo manifesto é H". São pedidos: quem decide é o `optboot`, que confere de novo a assinatura e o contador.
7. **Três falhas trocam de slot** (SDD 5.5). Um boot sem o recado de sucesso conta como falha, e o sucesso zera a conta. Se o outro slot também não serve, o `optboot` inicia o que tiver assinatura válida com `rescue` na linha de comando. Sem nenhum válido, mostra o motivo na tela e para.
8. **Contador de segurança contra volta forçada.** Ele só sobe quando uma versão corrige falha grave, não a cada versão. Quando um boot é confirmado, o mínimo aceito passa a ser o contador da imagem confirmada. Assim a versão anterior continua disponível para a volta, salvo quando voltar seria perigoso.

### Kernel

9. **`BootInfo` ganha, no fim, slot, número do boot, se é boot de prova e versão do `optboot`**, e passa à versão 2. O `optboot` não é trocado junto com o slot, então a `BootInfo` vira contrato entre versões diferentes: só cresce pelo fim, e a imagem diz no manifesto a menor versão de `optboot` que aceita. Os serviços leem esses dados por uma classe nova de `sys_info`, sem syscall nova.
10. **`kernel:boot`, uma `Notification` que o kernel espera.** Um bit diz "boot confirmado" e outro pede o reinício da máquina. O `root` a recebe na partida e só o `svcmgr` fica com ela. Não há tipo de objeto nem syscall nova.
11. **Prazo do boot de prova.** Num slot ainda não confirmado, o kernel reinicia a máquina se a confirmação não chega em 180 s (ajustável no manifesto). Sem isso, um sistema que trava sem pânico ficaria parado até alguém desligar. O prazo não vale no resgate. Também não cobre um kernel travado de interrupções desligadas: isso pede um watchdog de hardware (M12).
12. **O boot por slot não tem prazo de vida.** Os limites do `svcmgr`, do `root` e do kernel ficam só para as imagens de teste. Se o `root` ou o `svcmgr` terminam sozinhos, a máquina reinicia.

### Serviços

13. **`updated` (TCB, SDD 13)** instala, confirma e troca:
    - **Instalar:** só com o slot em uso já confirmado. Lê o `.osi` de `/data/update`, confere assinatura, contador e versão do `optboot`, apaga o bloco 0 do outro slot, grava o resto, faz `flush`, lê tudo de volta e confere, e só então grava as assinaturas e o manifesto. Um corte no meio deixa o outro slot sem manifesto, e o ativo intacto.
    - **Confirmar:** quando os serviços do bootfs estão no ar, o volume do sistema montou e passaram 10 s sem queda. A senha do volume `data` não entra na conta, porque depende do usuário.
    - **Voltar:** recado de troca para o outro slot, se ele confere. A versão anterior já é a do boot seguinte (RNF-06).
14. **A IA não atualiza o sistema.** Mexer na cadeia de atualização é R4 (SDD 12.5): não há ferramenta para isso no catálogo. O usuário pede num cartão "Sistema" do Cockpit, e o `updated` pergunta ele mesmo na Faixa de Confiança antes de instalar, trocar ou reiniciar. O `cockpit` só repassa o pedido, e fica aberta uma pergunta por vez.
15. **`storaged`:** só o `updated` abre `boot` e o slot que não está em uso com escrita. O slot em uso é recusado para todos, qualquer que seja a capability (ADR 0056). A regra vale pelo nome do serviço conferido no `svcmgr`, como já é com o `modeld`.
16. **`svcmgr`** ganha dois métodos só para o `updated`: confirmar o boot e reiniciar a máquina, este depois do desligamento em ordem.

### Volume do sistema

17. **Os serviços saem do bootfs para o volume do sistema.** Ficam no bootfs os da lista do SDD 5.3 (`root`, `svcmgr`, `devmgr`, driver de disco, `storaged`, `optfs`, `keyd`, `rescue`) e o que eles precisam: `pcid`, `acpid`, `memd`, `logd`, `sysfs`, `updated`, e tela e teclado, para o resgate aparecer. Todos os manifestos de serviço ficam no bootfs, com o BLAKE3 de cada binário, que o `mkmanifest` já grava.
18. **`sysfs`**, um processo novo e fora da TCB, monta o volume do slot em uso com a biblioteca `optfs` e confere cada bloco lido até a raiz. A raiz vai também numa entrada do bootfs, coberta pela assinatura. O `sysfs` pergunta ao `svcmgr` qual binário falta e o entrega. O `svcmgr` nunca chama o `sysfs`, para não ficar preso a ele.
19. **O `svcmgr` copia o binário para memória só dele, confere o BLAKE3 contra o manifesto e só então o carrega.** Um disco, um driver ou um `sysfs` tomado não consegue pôr código no ar.

### Resgate, testes e o que fica de fora

20. **`rescue` mínimo:** texto na tela e no console, sem IA, só com o bootfs. Mostra versão, slots, motivo da falha e o fim do log, e aceita voltar ao outro slot e reiniciar. Rede, `optfs-check` e reset da IA (SDD 7.3) ficam para depois.
21. **Imagem de desenvolvimento.** O caminho de hoje (arquivos soltos na ESP e tudo no bootfs) continua para os cenários do `xtask`, atrás de uma opção de compilação do `optboot`. O `optboot` da imagem por slots não tem esse código.
22. **TLA+ antes do código** (SDD 18): modelo de `optboot`, `updated` e disco com corte de energia em qualquer passo.
23. **Continua no M10:** Secure Boot, medição e contador no TPM, chaves de verdade (raiz offline e intermediária de 1 ano), atualização do próprio `optboot`, servidor de atualização, metadados TUF e deltas `.oupd`.

## Alternativas consideradas

- **Kernel e bootfs na ESP, como no SDD:** segue a letra, mas põe um escritor de FAT32 na TCB e o slot em uso na mesma partição gravável do outro. Uma queda no meio pode estragar a ESP, e aí nenhum slot parte.
- **Mudar a variável UEFI com o sistema no ar:** dispensa a partição `boot`, mas o kernel teria de mapear e chamar o firmware. Rejeitada.
- **Todo o estado na partição `boot`, sem variável UEFI:** mais simples, mas quem escreve no disco abaixaria o contador de segurança.
- **Só o A/B do kernel e do bootfs, sem volume do sistema:** entrega a troca e a volta com metade do trabalho. O sistema inteiro seguiria na RAM e sem conferência a cada leitura. É o que se tem ao fim da onda 3 do backlog, e dá para parar ali.
- **Só Ed25519 até o M10:** uma tarefa a menos, mas contraria a ADR 0018, e o `optboot` já instalado não aceitaria a assinatura nova sem ser trocado.
- **Subir o contador de segurança a cada versão:** protege mais, mas acaba com a volta à versão anterior.

## Consequências

- Uma atualização ruim volta sozinha, e a energia pode cair em qualquer ponto sem deixar a máquina sem sistema.
- Sem Secure Boot, quem escreve no disco com a máquina desligada ainda troca o `optboot`. Sem TPM, quem apaga a memória do firmware zera o contador. As duas coisas ficam escritas no modelo de ameaças até o M10. A pergunta 8 da seção 10 dele se fecha em parte: o contador fica na variável UEFI.
- Até o M10 a atualização só chega como arquivo em `/data/update`. Não há como baixá-la.
- Desligar a máquina antes da confirmação, três vezes seguidas, troca de slot. Com 10 s de prazo deve ser raro, e o Cockpit avisa quando acontece.
- Três cópias do sistema no disco: dois slots e o `.osi`, que o usuário pode apagar.
- Um serviço do volume do sistema reinicia lendo o disco. O RNF-06 (100 ms) precisa ser medido; se não couber, os serviços que reiniciam sempre ficam no bootfs.
- A RAM liberada no Lite é o que sai do bootfs. O número só vem na medição da T-560.
- `optboot`, `svcmgr`, `storaged`, `updated` e o kernel mudam: revisão de TCB em todos os PRs deles.
- Tarefas e ordem em `docs/backlog/imagem-ab.md`.
- Qualquer mudança no que está acima exige ADR nova.

## Decisões aprovadas pelo Eduardo em 2026-12-30

1. Kernel e bootfs dentro da partição do slot, e não na ESP (desvio do SDD).
2. Partição `boot` de 1 MiB para o recado do sistema ao próximo boot (não está no SDD).
3. Assinatura dupla já, com chaves de teste até o M10.
4. A IA fica sem acesso à atualização: o pedido é do usuário, com o sim na Faixa.
5. Os serviços passam do bootfs para o volume do sistema.
6. A imagem A/B sai do M10 e é feita agora; Secure Boot, TPM, rede e deltas continuam lá.
