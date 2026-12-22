# Fontes da interface (ADR 0075, item 8)

Duas famílias com licença SIL OFL 1.1, em arquivos TTF estáticos, **sem
modificação** e sem subconjunto (o Inter tem nome reservado, RFN, e a OFL
proíbe usar o nome numa versão modificada). Cada arquivo tem o SHA-256 em
`fontes.sha256`; o `cargo xtask check` confere o hash e lê o arquivo inteiro
com o `ofont`. Trocar uma fonte é uma mudança visível dos dois arquivos e
precisa de ADR (ADR 0075: qualquer mudança no que foi decidido).

| Arquivo | Uso | Licença |
|---|---|---|
| `Inter-Regular.ttf`, `Inter-Medium.ttf`, `Inter-SemiBold.ttf` | interface | `OFL-Inter.txt` |
| `JetBrainsMono-Regular.ttf` | Resgate, terminal, números tabulares | `OFL-JetBrainsMono.txt` |

## Origem

- Inter 4.1: <https://github.com/rsms/inter/releases/download/v4.1/Inter-4.1.zip>
  (SHA-256 do zip `9883fdd4a49d4fb66bd8177ba6625ef9a64aa45899767dde3d36aa425756b11e`),
  arquivos `extras/ttf/Inter-{Regular,Medium,SemiBold}.ttf` (a pasta `extras/ttf`
  do release tem as instâncias estáticas; o `Inter.ttc` e as variáveis ficam de fora).
  Licença copiada de `LICENSE.txt` do zip.
- JetBrains Mono 2.304: <https://github.com/JetBrains/JetBrainsMono/releases/download/v2.304/JetBrainsMono-2.304.zip>
  (SHA-256 do zip `6f6376c6ed2960ea8a963cd7387ec9d76e3f629125bc33d1fdcd7eb7012f7bbf`),
  arquivo `fonts/ttf/JetBrainsMono-Regular.ttf`. Licença copiada de `OFL.txt` do zip.
- Baixados em 2026-12-22 (T-712a).

## O que o `ofont` lê

Todas têm contornos `glyf` (quadráticas), `cmap` formato 4 e 12, `hmtx`,
`GPOS` (kerning e marcas) e `GSUB`; nenhuma tem a tabela `kern` antiga. O
bytecode de hinting (`fpgm`, `prep`, `cvt `) é ignorado: o hinting leve é do
`forge` (T-712b).
