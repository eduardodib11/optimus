# Aceite do TLS no M6: interoperabilidade e casos de recusa (T-657)

O cliente TLS 1.3 do `tlsd` (`lib/otls`, com o verificador do `optcrypt`) foi
testado contra um servidor independente: o `rustls` 0.23 com `aws-lc-rs`, que
fala o grupo híbrido `X25519MLKEM768` (`tools/tlshost`). O OpenSSL 3.5 do
backlog não está nos *runners* do CI (Ubuntu 24.04 traz o 3.0, sem o grupo), e
o `tlshost` cobre o mesmo papel (ADR 0070, item 12) com os casos de recusa à
mão.

Os testes rodam em `cargo xtask test unit` (e `all`): o cliente fala com o
servidor por um soquete de verdade, no host (`tools/tlshost/tests/interop.rs`).
Os certificados são de teste e ficam em `tools/tlshost/fixtures` (`gerar.sh`).

| Caso | Servidor | Esperado | Teste |
|---|---|---|---|
| Handshake híbrido e GET, folha ECDSA P-256, RSA 2048 (PSS) e Ed25519 | TLS 1.3, `X25519MLKEM768` | conecta; o servidor registra `kx=X25519MLKEM768` | `handshake_hibrido_com_cada_tipo_de_chave` |
| Cada suíte do ADR 0070, item 3 | só ChaCha20-Poly1305, só AES-256-GCM (onde há AES-NI) | conecta com a suíte do servidor | `cada_suite_das_duas` |
| 1 MiB de dados e `KeyUpdate` do servidor | TLS 1.3 | corpo íntegro; troca de chaves sem perder dado | `um_mebibyte_e_troca_de_chaves` |
| Servidor só TLS 1.2 | TLS 1.2 | recusado (`protocol_version`, alerta 70 do servidor; `Tls12Only` se ele respondesse como 1.2) | `servidor_so_com_tls12_e_recusado` |
| Servidor sem o grupo híbrido (ADR 0070, item 4) | TLS 1.3, só `x25519` | recusado (`handshake_failure`, alerta 40 do servidor) | `servidor_sem_o_grupo_hibrido_e_recusado` |
| Nome errado | folha para `tls.optimus.test` | `NameMismatch` | `nome_raiz_e_pin` |
| Raiz desconhecida | idem | `UnknownIssuer` | `nome_raiz_e_pin` |
| `pin` certo, errado e de outra folha | idem | passa sem raízes; `BadCertificate` nos outros dois | `nome_raiz_e_pin` |
| OCSP bom, e com `Require` | OCSP grampeado bom | conecta; `Ocsp::Good` | `ocsp_grampeado` |
| OCSP revogado | OCSP grampeado revogado | recusado: `Revoked` (alerta 44) | `ocsp_grampeado` |
| Sem OCSP | sem grampo | conecta com `Ocsp::Absent`; recusado com `Require` (`StapleRequired`) | `ocsp_grampeado` |
| OCSP de outro certificado | grampo da folha P-256 numa folha RSA | ignorado por padrão (`NoMatch`); recusado com `Require` | `ocsp_grampeado` |
| Servidor pede certificado ao cliente | `client_auth` | o cliente manda `Certificate` vazio; o servidor encerra com `certificate_required` (116) | `servidor_que_pede_certificado_ao_cliente` |

Os casos de mensagens malformadas (`ServerHello` com extensão repetida, HRR,
`CertificateVerify` e `Finished` errados, registros truncados) ficam nos testes
do próprio `otls` (`client_tests`, `msg_tests`) e no fuzz do handshake
(T-658), onde o servidor de teste é escrito para errar de propósito.

## Dentro da imagem (T-654 e T-657)

O `netcli` (cliente de teste, com `NetAccess` para o `tools/tlshost`) fala com o
`tlsd` da imagem; o `cargo xtask test virtio` sobe o `tlshost` no host (portas
47109 a 47112, `target/tlshost.log` guarda o que ele registrar) e confere os
marcadores do serial. O destino atravessa o `netd` com a política do cliente:
o `tlsd` recebe o endpoint do `netd` do próprio cliente, com `GRANT`, e abre o
socket por ele.

| Caso | Marcador | O que prova |
|---|---|---|
| GET em modo `pin`, servidor com `X25519MLKEM768` | `netcli: tls: GET ao servidor do host` | handshake híbrido completo e dados nos dois sentidos pelos anéis |
| Servidor só TLS 1.2 | `netcli: tls: servidor só TLS 1.2 recusado` | o cliente vê o código grosso 5 (`Tls12Only`), sem detalhe de decifragem |
| Servidor sem o grupo híbrido | `netcli: tls: servidor sem grupo híbrido recusado` | código grosso 6 (sem grupo ou suíte em comum) |
| Destino fora da política `NetAccess` | `netcli: tls: destino fora da lista negado` | `Denied` vem do `netd`, pelo badge do cliente |
| Modo cadeia sem hora confiável | `netcli: tls: sem hora confiável, ClockUnsynced` | falha fechada, sem tráfego (o `timed` não sincroniza no M6) |
| DoT: nome existente (T-656) | `netcli: dot: nome resolvido pelo servidor DoT do host` | `odot` + `tlsd` + `netd`: consulta `A` com prefixo de tamanho, 10.9.9.9 |
| DoT: nome inexistente, mesma conexão | `netcli: dot: nome inexistente deu NXDOMAIN` | a conexão atende consultas em sequência |
| DoT: resposta com ID errado | `netcli: dot: resposta com ID errado recusada` | `WrongId`: resposta falsa não vale |

Notas de execução, para quem mexer na imagem:

- O handshake leva alguns segundos sob TCG, e o cenário com VT-d ainda mais:
  as janelas do `xtask` (`svcmgr.janela`) e o prazo do cenário virtio subiram, e
  o `root` espera o `svcmgr` até 10 min (era 30 s).
- `otls`, `ox509` e `optcrypt` compilam com `opt-level = 2` também no perfil de
  desenvolvimento: em nível 0 o ML-KEM gasta mais pilha do que os 64 KiB fixos
  do processo e custa dezenas de segundos por handshake.
- O `tlsd` espera chamadas por até 5 ms enquanto há conexão. Com 1 ms ele
  acordava tanto que os clientes de prioridade menor ficavam sem CPU.
- A pilha de 64 KiB é o limite: o `Inner` do cliente TLS e os buffers grandes
  ficam na heap (`Box`), e o pico medido no host é de uns 45 KiB.
- A sessão acabada fica no `tlsd` por até 30 s, ou até o `close` do cliente,
  para ele ler o motivo no anel antes de a conexão sumir.
