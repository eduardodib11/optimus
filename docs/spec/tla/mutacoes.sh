#!/usr/bin/env bash
# Liga um defeito de cada vez no ImagemAB.tla e confere que o TLC acusa a
# propriedade esperada (T-550). Uso: ./mutacoes.sh /caminho/tla2tools.jar
set -u
jar=$(realpath "${1:?uso: $0 tla2tools.jar}")
cd "$(dirname "$0")"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

NORMAL='"fabrica", "grave", "ruim"'
ATAQUE='"fabrica", "grave", "falsa"'

# defeito | propriedade que tem de cair | tipo | há atacante?
casos='
semBarreira|ConfereInteiro|INVARIANT|FALSE
manifestoAntes|ConfereInteiro|INVARIANT|FALSE
semReleitura|ConfereInteiro|INVARIANT|FALSE
instalaSemConfirmar|HaSlotQueParte|INVARIANT|FALSE
confirmaSemFlush|HaSlotQueParte|INVARIANT|FALSE
umRegistro|HaSlotQueParte|INVARIANT|FALSE
recadoNaoAcumula|HaSlotQueParte|INVARIANT|FALSE
trocaAntesDeConfirmar|SoConfirmaBoa|INVARIANT|FALSE
trocaSemContador|ContadorRespeitado|INVARIANT|FALSE
alvoPeloRecado|SlotEmUsoIntacto|PROPERTY|FALSE
recadoSemNumero|SempreVolta|PROPERTY|FALSE
confirmadoSemHash|SempreVolta|PROPERTY|FALSE
semPrazo|SempreVolta|PROPERTY|FALSE
resgateSoOutro|SempreVolta|PROPERTY|FALSE
resgateSemContador|ContadorRespeitado|INVARIANT|TRUE
confirmaSemConferir|ContadorDeAssinada|INVARIANT|TRUE
semHashDoKernel|SoAssinada|INVARIANT|TRUE
nenhum|NuncaResgata|INVARIANT|FALSE
nenhum|NuncaConfirmaEmB|INVARIANT|FALSE
nenhum|NuncaSobeContador|INVARIANT|FALSE
nenhum|NuncaVolta|INVARIANT|FALSE
'

roda() {
  IFS='|' read -r defeito prop tipo atacante <<<"$1"
  local d="$tmp/$defeito-$prop" imagens=$NORMAL
  [ "$atacante" = TRUE ] && imagens=$ATAQUE
  mkdir "$d" && cp ImagemAB.tla "$d" && cd "$d" || return 1
  printf 'CONSTANTS\n Imagens = {%s}\n Atacante = %s\n Defeito = "%s"\nSPECIFICATION Spec\n%s %s\n' \
    "$imagens" "$atacante" "$defeito" "$tipo" "$prop" > m.cfg
  java -XX:+UseSerialGC -Xmx2g -cp "$jar" tlc2.TLC -workers 1 -config m.cfg ImagemAB.tla > saida 2>&1
  if grep -Eq "$prop is violated|Temporal propert.*violated" saida; then
    echo "ok     $defeito: $prop acusada"
  else
    echo "FALHOU $defeito: $prop não foi acusada"
    grep -E '^Error|No error' saida
  fi
}
export -f roda
export tmp jar NORMAL ATAQUE
printf '%s' "$casos" | grep . | xargs -P "$(nproc)" -I{} bash -c 'roda "$1"' _ {} | sort | tee "$tmp/resumo"
! grep -q '^FALHOU' "$tmp/resumo"
