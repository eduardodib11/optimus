---------------------------- MODULE ImagemAB -----------------------------
(* Optimus OS -- troca de slot da imagem A/B com corte de energia em       *)
(* qualquer passo (T-550; ADR 0057, SDD v1.0 §5.5, §9.2, §18).             *)
(* Três atores: optboot (dono da variável UEFI), updated (instala, confirma*)
(* e pede a troca) e o disco, com cache de escrita: até o flush, um corte  *)
(* deixa cada bloco sujo com o valor velho, com o novo ou com lixo.        *)
(* Três abstrações exatas mantêm o modelo finito sem limitar os boots:     *)
(* - número do boot: um recado só vale no boot seguinte ao que o gravou.   *)
(*   Aqui o optboot apaga os recados ao avançar o número; no código eles   *)
(*   ficam no disco e são ignorados pelo número;                           *)
(* - sequência dos dois registros: módulo 3, porque dois registros válidos *)
(*   têm sempre sequências vizinhas;                                       *)
(* - bloco 0 e bloco 1 são uma peça só, o "selo": são gravados entre os    *)
(*   mesmos dois flushes e só valem juntos.                                *)
(* `Defeito` liga uma mutação de cada vez (mutacoes.sh); "nenhum" é a ADR. *)
EXTENDS Naturals, FiniteSets

CONSTANTS Imagens,   \* imagens que existem, com "fabrica", a que vem em A
          Atacante,  \* TRUE: alguém grava no disco com a máquina desligada
          Defeito    \* mutação ligada, ou "nenhum"

Slots  == {1, 2}                       \* sys-a e sys-b
Outro(s) == 3 - s
Partes == {"selo", "kb", "vol"}  \* manifesto e assinaturas, kernel+bootfs, volume
Lixo   == "lixo"                       \* apagado, gravado pela metade ou ausente
MaxFalhas == 3

Contador(i) == CASE i \in {"fabrica", "nova"} -> 1
                 [] i \in {"grave", "ruim"}   -> 2
                 [] i = "falsa"               -> 3
Boa(i)      == i # "ruim"    \* sobe e consegue se confirmar
Assinada(i) == i # "falsa"

VARIABLES disco,  \* disco[s][p]: o que sobrevive a um corte
          cache,  \* o que se lê com a máquina ligada (igual ao disco após flush)
          rd, rc, \* os dois registros da partição `boot`, no disco e no cache
          var,    \* variável UEFI; SetVariable é atômica
          pc,     \* "semluz", "optboot", "rodando" ou "parado" (nenhum slot serve)
          uso,    \* slot e imagem no ar, boot de prova? resgate?
          ok,     \* este boot já foi confirmado (kernel avisado)
          passo,  \* em que ponto da operação está o updated
          img,    \* imagem que está sendo instalada
          houve   \* fantasma: alguma imagem já foi confirmada

vars == <<disco, cache, rd, rc, var, pc, uso, ok, passo, img, houve>>

Vazio  == [p \in Partes |-> Lixo]
Cheio(i) == [p \in Partes |-> i]
RecLixo == [vale |-> FALSE, ok |-> FALSE, para |-> 0, h |-> Lixo, seq |-> 0]
SemUso == [slot |-> 0, img |-> Lixo, prova |-> FALSE, resgate |-> FALSE]

Init == /\ disco = [s \in Slots |-> IF s = 1 THEN Cheio("fabrica") ELSE Vazio]
        /\ cache = disco
        /\ rd = [i \in {1, 2} |-> RecLixo] /\ rc = rd
        /\ var = [ativo |-> 1, rodou |-> FALSE, falhas |-> [s \in Slots |-> 0],
                  conf |-> [s \in Slots |-> Lixo], min |-> 0]
        /\ pc = "semluz" /\ uso = SemUso /\ ok = FALSE
        /\ passo = "livre" /\ img = Lixo /\ houve = FALSE

\* O que o optboot confere: assinaturas do manifesto e SHA-256 do kernel e do
\* bootfs. O volume do sistema NÃO entra: é lido com a máquina já no ar.
Confere(d) == /\ d.selo # Lixo /\ Assinada(d.selo)
              /\ d.kb = d.selo \/ Defeito = "semHashDoKernel"

\* Registro válido mais novo (0 se nenhum vale).
Ultimo(r) == IF r[1].vale /\ r[2].vale
             THEN IF r[1].seq = (r[2].seq + 1) % 3 THEN 1 ELSE 2
             ELSE IF r[1].vale THEN 1 ELSE IF r[2].vale THEN 2 ELSE 0
Recado(r) == IF Ultimo(r) = 0 THEN RecLixo ELSE r[Ultimo(r)]

----------------------------------------------------------------------------
(* optboot: lê a variável, o recado e os slots, decide, grava a variável e *)
(* só então parte. Um corte antes da gravação não muda nada; depois dela é *)
(* igual a um corte no começo do boot. Por isso é um passo só.             *)

Optboot ==
  /\ pc = "optboot"
  /\ LET m    == Recado(rd)
         a    == IF Defeito = "trocaAntesDeConfirmar" /\ m.para # 0
                 THEN m.para ELSE var.ativo
         \* 1. O boot anterior deu certo? Só vale se o slot ainda confere.
         c    == /\ m.ok
                 /\ \/ Confere(disco[a]) /\ Contador(disco[a].selo) >= var.min
                    \/ Defeito = "confirmaSemConferir" /\ disco[a].selo # Lixo
         conf == IF c THEN [var.conf EXCEPT ![a] = disco[a].selo] ELSE var.conf
         min  == IF c THEN Contador(disco[a].selo) ELSE var.min
         f1   == IF c THEN [var.falhas EXCEPT ![a] = 0]
                 ELSE IF var.rodou /\ var.falhas[a] < MaxFalhas
                 THEN [var.falhas EXCEPT ![a] = @ + 1] ELSE var.falhas
         Serve(s) == Confere(disco[s]) /\ Contador(disco[s].selo) >= min
         \* 2. Pedido de troca: zera as falhas do slot pedido.
         t    == /\ m.para # 0 /\ m.h = disco[m.para].selo
                 /\ \/ Serve(m.para)
                    \/ Defeito = "trocaSemContador" /\ Confere(disco[m.para])
         a2   == IF t THEN m.para ELSE a
         f2   == IF t THEN [f1 EXCEPT ![a2] = 0] ELSE f1
         o    == Outro(a2)
         \* 3. Escolha: o ativo, o outro, resgate no que servir, ou parar.
         Tenta(s) == /\ f2[s] < MaxFalhas
                     /\ Serve(s) \/ (Defeito = "trocaSemContador" /\ t /\ s = a2)
         R(s) == Serve(s) \/ (Defeito = "resgateSemContador" /\ Confere(disco[s]))
         s    == IF Tenta(a2) THEN a2 ELSE IF Tenta(o) THEN o
                 ELSE IF R(a2) THEN a2 ELSE IF R(o) THEN o ELSE 0
         resg == s # 0 /\ ~Tenta(s)
     IN /\ var' = [ativo |-> IF s = 0 \/ resg THEN a2 ELSE s, rodou |-> TRUE,
                   falhas |-> f2, conf |-> conf, min |-> min]
        /\ IF s = 0 THEN pc' = "parado" /\ uso' = SemUso
           ELSE /\ pc' = "rodando"
                /\ uso' = [slot |-> s, img |-> disco[s].kb, resgate |-> resg,
                           prova |-> IF Defeito = "confirmadoSemHash"
                                     THEN conf[s] = Lixo
                                     ELSE conf[s] # disco[s].selo]
  \* O número do boot avançou: nenhum recado no disco é mais do último boot.
  /\ rd' = (IF Defeito = "recadoSemNumero" THEN rd ELSE [i \in {1, 2} |-> RecLixo])
  /\ rc' = rd'
  /\ UNCHANGED <<disco, cache, ok, passo, img, houve>>

----------------------------------------------------------------------------
(* Disco e energia.                                                        *)

Flush == disco' = cache /\ rd' = rc
SemFlush == UNCHANGED <<disco, rd>>

Desliga == /\ uso' = SemUso /\ ok' = FALSE /\ passo' = "livre" /\ img' = Lixo
           /\ UNCHANGED <<var, houve>>

\* Sem selo ninguém lê o resto do slot: esquecer o conteúdo poupa estados.
SemResto(d) == IF d.selo = Lixo THEN Vazio ELSE d

\* Cada bloco sujo fica velho, novo ou lixo, em qualquer combinação.
Corte ==
  /\ pc # "semluz" /\ pc' = "semluz"
  /\ LET sujos == {x \in Slots \X Partes : cache[x[1]][x[2]] # disco[x[1]][x[2]]}
         regs  == {i \in {1, 2} : rc[i] # rd[i]}
     IN \E k \in [sujos -> {"velho", "novo", "lixo"}],
           q \in [regs -> {"velho", "novo", "lixo"}] :
          /\ disco' = [s \in Slots |-> SemResto([p \in Partes |->
               IF <<s, p>> \notin sujos \/ k[<<s, p>>] = "velho" THEN disco[s][p]
               ELSE IF k[<<s, p>>] = "novo" THEN cache[s][p] ELSE Lixo])]
          /\ rd' = [i \in {1, 2} |->
               IF i \notin regs \/ q[i] = "velho" THEN rd[i]
               ELSE IF q[i] = "novo" THEN rc[i] ELSE RecLixo]
  /\ cache' = disco' /\ rc' = rd'
  /\ Desliga

Energia == /\ pc = "semluz" /\ pc' = "optboot"
           /\ UNCHANGED <<disco, cache, rd, rc, var, uso, ok, passo, img, houve>>

\* Reinício em ordem, pedido pelo usuário (no resgate, depois da escolha).
Reinicia == /\ pc = "rodando" /\ passo = "livre"
            /\ ok \/ (uso.resgate /\ Recado(rc).para # 0)
            /\ pc' = "optboot" /\ Flush /\ UNCHANGED <<cache, rc>>
            /\ Desliga

\* Kernel: a prova venceu sem confirmação. Só para quem não consegue se
\* confirmar; uma imagem boa e lenta demais é igual a um corte.
PodeConfirmar == Boa(uso.img) /\ cache[uso.slot].vol = uso.img
Prazo == /\ pc = "rodando" /\ uso.prova /\ ~uso.resgate /\ ~PodeConfirmar
         /\ Defeito # "semPrazo"
         /\ pc' = "optboot" /\ Flush /\ UNCHANGED <<cache, rc>>
         /\ Desliga

\* Com a máquina desligada, o atacante põe num slot o que quiser (kernel e
\* manifesto podem ser de imagens diferentes) ou forja um recado.
Adultera ==
  /\ Atacante /\ pc = "semluz"
  /\ \/ /\ \E s \in Slots, x, y \in Imagens :
             disco' = [disco EXCEPT ![s] =
                         [selo |-> x, kb |-> y, vol |-> y]]
        /\ cache' = disco' /\ UNCHANGED <<rd, rc>>
     \/ /\ \E c \in BOOLEAN, s \in Slots \cup {0}, h \in Imagens :
             rd' = [i \in {1, 2} |-> IF i = 2 THEN RecLixo ELSE
                      [vale |-> TRUE, ok |-> c, para |-> s,
                       h |-> h, seq |-> 0]]
        /\ rc' = rd' /\ UNCHANGED <<disco, cache>>
  /\ UNCHANGED <<var, pc, uso, ok, passo, img, houve>>

----------------------------------------------------------------------------
(* updated: um processo só, uma operação por vez.                          *)

Ocioso == pc = "rodando" /\ passo = "livre"
Segue(de, para) == pc = "rodando" /\ passo = de /\ passo' = para

\* Grava no registro que não é o mais novo. O recado é inteiro: leva o
\* sucesso deste boot e a troca pedida, porque o optboot só lê o último.
GravaRecado(sucesso, para, h) ==
  LET u == Ultimo(rc)
      i == IF u = 0 \/ Defeito = "umRegistro" THEN 1 ELSE 3 - u
      q == IF u = 0 THEN 0 ELSE (rc[u].seq + 1) % 3
  IN rc' = [rc EXCEPT ![i] = [vale |-> TRUE, ok |-> sucesso,
                              para |-> para, h |-> h, seq |-> q]]

\* Confirmar: grava, faz flush e só então avisa o kernel (ok).
Confirma ==
  /\ Ocioso /\ ~ok /\ ~uso.resgate /\ PodeConfirmar
  /\ GravaRecado(TRUE, 0, Lixo)
  /\ IF Defeito = "confirmaSemFlush"
     THEN ok' = TRUE /\ houve' = TRUE /\ UNCHANGED passo
     ELSE passo' = "confirmando" /\ UNCHANGED <<ok, houve>>
  /\ SemFlush /\ UNCHANGED <<cache, var, pc, uso, img>>
Confirmado ==
  /\ Segue("confirmando", "livre") /\ Flush /\ ok' = TRUE /\ houve' = TRUE
  /\ UNCHANGED <<cache, rc, var, pc, uso, img>>

\* Slot que a instalação escreve: sempre o que não está no ar.
Alvo == IF Defeito = "alvoPeloRecado" /\ Recado(rc).para # 0
        THEN Outro(Recado(rc).para) ELSE Outro(uso.slot)

\* 1. Apaga o bloco 0 do outro slot. O contador se compara com o da imagem no
\* ar: confirmada, é ela que dá o mínimo aceito no próximo boot.
Instala(i) ==
  /\ Ocioso /\ ~uso.resgate /\ (ok \/ Defeito = "instalaSemConfirmar")
  /\ Assinada(i) /\ Contador(i) >= Contador(uso.img)
  /\ passo' = (IF Defeito = "semBarreira" THEN "limpo" ELSE "apagado")
  /\ img' = i /\ cache' = [cache EXCEPT ![Alvo].selo = Lixo]
  /\ SemFlush /\ UNCHANGED <<rc, var, pc, uso, ok, houve>>
\* 2. Barreira: o manifesto velho some antes de o corpo mudar.
Barreira == /\ Segue("apagado", "limpo") /\ Flush
            /\ UNCHANGED <<cache, rc, var, pc, uso, ok, img, houve>>
\* 3. Grava o corpo; o disco pode gravar errado sem avisar.
Corpo == /\ Segue("limpo", "corpo")
         /\ \E k, v \in {img, Lixo} :
              cache' = [cache EXCEPT ![Alvo] =
                [selo |-> IF Defeito = "manifestoAntes" THEN img ELSE @.selo,
                 kb |-> k, vol |-> v]]
         /\ SemFlush /\ UNCHANGED <<rc, var, pc, uso, ok, img, houve>>
\* 4. Flush do corpo.
Gravado == /\ Segue("corpo", "gravado") /\ Flush
           /\ UNCHANGED <<cache, rc, var, pc, uso, ok, img, houve>>
\* 5. Lê tudo de volta; se confere, grava assinaturas e manifesto.
Sela == /\ pc = "rodando" /\ passo = "gravado"
        /\ IF \/ cache[Alvo].kb = img /\ cache[Alvo].vol = img
              \/ Defeito = "semReleitura"
           THEN /\ passo' = "selado"
                /\ cache' = [cache EXCEPT ![Alvo].selo = img]
                /\ UNCHANGED img
           ELSE /\ passo' = "livre" /\ img' = Lixo
                /\ cache' = [cache EXCEPT ![Alvo] = SemResto(@)]
        /\ SemFlush /\ UNCHANGED <<rc, var, pc, uso, ok, houve>>
\* 6. Flush do manifesto: a instalação acabou, a troca é outro pedido.
Selado == /\ Segue("selado", "livre") /\ Flush /\ img' = Lixo
          /\ UNCHANGED <<cache, rc, var, pc, uso, ok, houve>>

\* Trocar (depois de instalar) ou voltar à versão anterior.
Troca == /\ Ocioso /\ ok /\ Confere(cache[Outro(uso.slot)])
         /\ GravaRecado(Defeito # "recadoNaoAcumula", Outro(uso.slot),
                        cache[Outro(uso.slot)].selo)
         /\ passo' = "pedindo"
         /\ SemFlush /\ UNCHANGED <<cache, var, pc, uso, ok, img, houve>>
\* No resgate o usuário escolhe um slot, inclusive o mesmo.
Resgata(s) == /\ Ocioso /\ uso.resgate /\ Recado(rc).para = 0
              /\ Confere(cache[s])
              /\ s # uso.slot \/ Defeito # "resgateSoOutro"
              /\ GravaRecado(FALSE, s, cache[s].selo) /\ passo' = "pedindo"
              /\ SemFlush /\ UNCHANGED <<cache, var, pc, uso, ok, img, houve>>
Pedido == /\ Segue("pedindo", "livre") /\ Flush
          /\ UNCHANGED <<cache, rc, var, pc, uso, ok, img, houve>>

----------------------------------------------------------------------------
Next == \/ Optboot \/ Corte \/ Energia \/ Reinicia \/ Prazo \/ Adultera
        \/ Confirma \/ Confirmado
        \/ (\E i \in Imagens : Instala(i)) \/ Barreira \/ Corpo \/ Gravado
        \/ Sela \/ Selado
        \/ Troca \/ (\E s \in Slots : Resgata(s)) \/ Pedido

\* O usuário só é obrigado a agir no resgate, e lá acaba tentando cada slot.
Spec == /\ Init /\ [][Next]_vars
        /\ WF_vars(Optboot) /\ WF_vars(Energia) /\ WF_vars(Prazo)
        /\ WF_vars(Confirma) /\ WF_vars(Confirmado) /\ WF_vars(Pedido)
        /\ WF_vars(uso.resgate /\ Reinicia)
        /\ \A s \in Slots : SF_vars(Resgata(s))

----------------------------------------------------------------------------
Valores == Imagens \cup {Lixo}
TypeOK == /\ disco \in [Slots -> [Partes -> Valores]]
          /\ cache \in [Slots -> [Partes -> Valores]]
          /\ var.ativo \in Slots /\ var.min \in 0..3
          /\ var.falhas \in [Slots -> 0..MaxFalhas]
          /\ var.conf \in [Slots -> Valores]
          /\ pc \in {"semluz", "optboot", "rodando", "parado"}
          /\ uso.slot \in Slots \cup {0} /\ ok \in BOOLEAN

\* O slot no ar nunca é escrito, nem no cache.
SlotEmUsoIntacto ==
  [][pc = "rodando" => /\ cache'[uso.slot] = cache[uso.slot]
                       /\ disco'[uso.slot] = disco[uso.slot]]_vars

\* Slot que passa no optboot está inteiro, volume do sistema incluído.
ConfereInteiro == \A s \in Slots : Confere(disco[s]) => disco[s].vol = disco[s].selo

\* Se já houve confirmação, há sempre no disco um slot inteiro, bom, aceito
\* pelo contador e confirmado (na variável, ou num recado que o próximo boot
\* vai ler). E o optboot nunca fica sem ter o que partir.
HaSlotQueParte ==
  houve => /\ pc # "parado"
           /\ \E s \in Slots : LET d == disco[s] IN
                /\ Confere(d) /\ d.vol = d.selo /\ Boa(d.selo)
                /\ Contador(d.selo) >= var.min
                /\ \/ var.conf[s] = d.selo
                   \/ var.ativo = s /\ Recado(rd).ok

\* Só imagem que funcionou fica marcada como confirmada.
SoConfirmaBoa == \A s \in Slots : var.conf[s] # Lixo => Boa(var.conf[s])

\* Contador de segurança: nunca desce, só sobe por imagem assinada, e nada
\* abaixo dele parte, nem o resgate.
ContadorNuncaDesce == [][var'.min >= var.min]_vars
ContadorDeAssinada == var.min \in {0} \cup {Contador(i) : i \in {j \in Imagens : Assinada(j)}}
ContadorRespeitado == pc = "rodando" => Contador(uso.img) >= var.min
SoAssinada == pc = "rodando" => Assinada(uso.img)

\* Se a energia para de cair, a máquina sempre volta a um sistema confirmado
\* no ar: a imagem ruim volta sozinha e o resgate tem saída.
SempreVolta == <>[](pc # "semluz") => []<>(ok /\ ~uso.resgate)

\* Testemunhas: situações que o modelo tem de alcançar. mutacoes.sh espera que
\* o TLC viole cada uma; sem isso, as invariantes poderiam valer no vazio.
NuncaResgata == ~uso.resgate
NuncaConfirmaEmB == ~(ok /\ uso.slot = 2)
NuncaSobeContador == var.min < 2
NuncaVolta == ~(ok /\ uso.slot = 1 /\ var.falhas[2] = MaxFalhas)
=============================================================================
