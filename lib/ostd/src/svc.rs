//! Cliente de `optimus.svc.Supervisor@1` (ADR 0034, item 6): o que um
//! serviço iniciado pelo `svcmgr` faz na partida.
//!
//! O `svcmgr` passa o canal de controle em `rdi` e a cota do processo em
//! `rsi` (a cota também está no descritor; vem em `rsi` porque o corpo do
//! descritor viaja no buffer de IPC, que precisa dela para existir).
//! [`Session::start`] cria o buffer, chama `bootstrap` e devolve o
//! descritor; [`Session::ready`] avisa o fim da partida.

use kabi::{Error, Handle};

use crate::ipc::{self, Buffer, DEFAULT_BUFFER_VA};
pub use osvc::{Boot, CapDesc, DriverInfo, FaultReason, Method, SvcError};

/// Quanto esperar o `svcmgr` em cada chamada, em ns.
const WAIT_NS: u64 = 5_000_000_000;

/// O serviço diante do `svcmgr`.
pub struct Session {
    control: Handle,
    /// O buffer de IPC da thread inicial (fica com o serviço).
    pub buffer: Buffer,
    /// O descritor de partida.
    pub boot: Boot,
}

fn deadline() -> u64 {
    crate::time::now_ns().saturating_add(WAIT_NS)
}

impl Session {
    /// Inicia o `ostd`, cria o buffer de IPC e pede o descritor.
    ///
    /// # Errors
    ///
    /// Os do kernel e `InvalidArgument` para resposta fora do protocolo.
    pub fn start(args: [u64; 3]) -> Result<Self, Error> {
        let control = Handle::from_raw(u32::try_from(args[0]).map_err(|_| Error::InvalidArgument)?);
        let quota = Handle::from_raw(u32::try_from(args[1]).map_err(|_| Error::InvalidArgument)?);
        crate::rt::init(crate::rt::Env { quota });
        let mut buffer = Buffer::new(
            quota,
            crate::vm::SELF,
            Handle::from_raw(0),
            DEFAULT_BUFFER_VA,
        )?;
        let mut body = [0u8; osvc::MAX_BOOT_BYTES];
        let (label, n) = ipc::call_corpo(
            control,
            &mut buffer,
            osvc::label(Method::Bootstrap),
            &[],
            &mut body,
            deadline(),
        )?;
        if label != osvc::REPLY_OK {
            return Err(Error::AccessDenied);
        }
        let boot = osvc::decode_boot(&body[..n]).map_err(|_| Error::InvalidArgument)?;
        Ok(Self {
            control,
            buffer,
            boot,
        })
    }

    /// `ready()`: a partida acabou e o serviço atende.
    ///
    /// # Errors
    ///
    /// Os do kernel e `AccessDenied` se o `svcmgr` recusar.
    pub fn ready(&mut self) -> Result<(), Error> {
        let r = ipc::call(
            self.control,
            &ipc::Message::new(osvc::label(Method::Ready), &[]),
            deadline(),
        )?;
        if r.msg.label == osvc::REPLY_OK {
            Ok(())
        } else {
            Err(Error::AccessDenied)
        }
    }

    /// `connect(interface, minor)`: a capability `SEND` do provedor de
    /// `interface` (o `interface_id` da ADR 0033), com versão menor de pelo
    /// menos `minor`.
    ///
    /// # Errors
    ///
    /// Os do kernel; `AccessDenied` com o `SvcError` em `Err` do segundo
    /// nível ([`Session::connect_svc`]).
    pub fn connect(&mut self, interface: u32, minor: u16) -> Result<Handle, Error> {
        self.connect_svc(interface, minor)?
            .map_err(|_| Error::AccessDenied)
    }

    /// Como [`Session::connect`], mas devolve o `SvcError` do `svcmgr`.
    ///
    /// # Errors
    ///
    /// Os do kernel e `InvalidArgument` para resposta fora do protocolo.
    pub fn connect_svc(
        &mut self,
        interface: u32,
        minor: u16,
    ) -> Result<Result<Handle, SvcError>, Error> {
        self.connect_svc_until(interface, minor, deadline())
    }

    /// Como [`Session::connect_svc`], com o prazo da chamada (em ns do
    /// relógio monotônico). Quem espera um provedor subir repete com prazos
    /// curtos, para não ficar preso a um `svcmgr` que já desligou.
    ///
    /// # Errors
    ///
    /// Os de [`Session::connect_svc`]; `TimedOut` se o prazo vencer.
    pub fn connect_svc_until(
        &mut self,
        interface: u32,
        minor: u16,
        deadline: u64,
    ) -> Result<Result<Handle, SvcError>, Error> {
        let mut req = [0u8; osvc::MAX_SHORT_BYTES];
        let n =
            osvc::encode_connect(interface, minor, &mut req).map_err(|_| Error::InvalidArgument)?;
        let mut body = [0u8; osvc::MAX_SHORT_BYTES];
        let (label, m) = ipc::call_corpo(
            self.control,
            &mut self.buffer,
            osvc::label(Method::Connect),
            &req[..n],
            &mut body,
            deadline,
        )?;
        if label == osvc::REPLY_OK {
            let h = self.buffer.get().caps[0];
            return if h == 0 {
                Err(Error::InvalidArgument)
            } else {
                Ok(Ok(Handle::from_raw(h)))
            };
        }
        osvc::decode_error(&body[..m])
            .map(Err)
            .map_err(|_| Error::InvalidArgument)
    }

    /// `name_of(id)`: o nome do serviço `id` (o id é a metade baixa de um
    /// badge de serviço), copiado para `out`; devolve os bytes.
    ///
    /// # Errors
    ///
    /// Os do kernel, `AccessDenied` se o `svcmgr` recusar e
    /// `InvalidArgument` se `out` não couber o nome.
    pub fn name_of(&mut self, id: u32, out: &mut [u8]) -> Result<usize, Error> {
        let mut req = [0u8; osvc::MAX_SHORT_BYTES];
        let n = osvc::encode_name_of(id, &mut req).map_err(|_| Error::InvalidArgument)?;
        let mut body = [0u8; osvc::MAX_SHORT_BYTES];
        let (label, m) = ipc::call_corpo(
            self.control,
            &mut self.buffer,
            osvc::label(Method::NameOf),
            &req[..n],
            &mut body,
            deadline(),
        )?;
        if label != osvc::REPLY_OK {
            return Err(Error::AccessDenied);
        }
        let name = osvc::decode_name(&body[..m]).map_err(|_| Error::InvalidArgument)?;
        let dst = out.get_mut(..name.len()).ok_or(Error::InvalidArgument)?;
        dst.copy_from_slice(name.as_bytes());
        Ok(name.len())
    }

    /// `net_policy(id)` (1.4): o texto da necessidade `net:access:` do
    /// manifesto do serviço `id` (o que vem depois do prefixo), copiado para
    /// `out`; devolve os bytes (zero se o serviço não tem a necessidade:
    /// sem `NetAccess`, ADR 0068). Só quem provê `optimus.net.Socket` recebe.
    ///
    /// # Errors
    ///
    /// Os do kernel, `AccessDenied` se o `svcmgr` recusar e
    /// `InvalidArgument` se `out` não couber o texto.
    pub fn net_policy(&mut self, id: u32, out: &mut [u8]) -> Result<usize, Error> {
        let mut req = [0u8; osvc::MAX_SHORT_BYTES];
        let n = osvc::encode_name_of(id, &mut req).map_err(|_| Error::InvalidArgument)?;
        let mut body = [0u8; osvc::MAX_POLICY_BYTES];
        let (label, m) = ipc::call_corpo(
            self.control,
            &mut self.buffer,
            osvc::label(Method::NetPolicy),
            &req[..n],
            &mut body,
            deadline(),
        )?;
        if label != osvc::REPLY_OK {
            return Err(Error::AccessDenied);
        }
        let text = osvc::decode_policy(&body[..m]).map_err(|_| Error::InvalidArgument)?;
        let dst = out.get_mut(..text.len()).ok_or(Error::InvalidArgument)?;
        dst.copy_from_slice(text.as_bytes());
        Ok(text.len())
    }

    /// `net_dns()` (1.5): o texto de `netd.dns` do bootfs (o servidor `DoT` e a
    /// política de queda, ADR 0076), copiado para `out`; devolve os bytes
    /// (zero se a imagem não traz o arquivo). Só quem provê
    /// `optimus.net.Socket` recebe.
    ///
    /// # Errors
    ///
    /// Os do kernel, `AccessDenied` se o `svcmgr` recusar e
    /// `InvalidArgument` se `out` não couber o texto.
    pub fn net_dns(&mut self, out: &mut [u8]) -> Result<usize, Error> {
        let mut body = [0u8; osvc::MAX_POLICY_BYTES];
        let (label, m) = ipc::call_corpo(
            self.control,
            &mut self.buffer,
            osvc::label(Method::NetDns),
            &[],
            &mut body,
            deadline(),
        )?;
        if label != osvc::REPLY_OK {
            return Err(Error::AccessDenied);
        }
        let text = osvc::decode_policy(&body[..m]).map_err(|_| Error::InvalidArgument)?;
        let dst = out.get_mut(..text.len()).ok_or(Error::InvalidArgument)?;
        dst.copy_from_slice(text.as_bytes());
        Ok(text.len())
    }

    /// O badge desta instância (geração e id), o do canal de controle: é o
    /// que o `netd` recebe de quem chama (ADR 0080).
    ///
    /// # Errors
    ///
    /// Os de [`crate::cap::info`].
    pub fn badge(&self) -> Result<u64, Error> {
        crate::cap::info(self.control).map(|i| i.badge)
    }

    /// `health()` (1.7): o que o `svcmgr` conta para o `statd`. Só quem provê
    /// `optimus.sys.Status` recebe.
    ///
    /// # Errors
    ///
    /// `AccessDenied` se o `svcmgr` recusou; os da chamada IPC.
    pub fn health_until(&mut self, until: u64) -> Result<osvc::Health, Error> {
        let mut body = [0u8; osvc::MAX_SHORT_BYTES];
        let (label, m) = ipc::call_corpo(
            self.control,
            &mut self.buffer,
            osvc::label(Method::Health),
            &[],
            &mut body,
            until,
        )?;
        if label != osvc::REPLY_OK {
            return Err(Error::AccessDenied);
        }
        osvc::decode_health(&body[..m]).map_err(|_| Error::InvalidArgument)
    }

    /// `fault_denied` (1.9): conta ao `svcmgr` que a falta em `address` do
    /// serviço `process` foi negada. Só quem provê `optimus.mem.Mem` pode.
    ///
    /// # Errors
    ///
    /// Os do kernel (`TimedOut` no prazo) e `AccessDenied` se o `svcmgr`
    /// recusar.
    pub fn fault_denied_until(
        &mut self,
        process: u32,
        reason: osvc::FaultReason,
        address: u64,
        until: u64,
    ) -> Result<(), Error> {
        let mut req = [0u8; osvc::MAX_SHORT_BYTES];
        let n = osvc::encode_fault(process, reason, address, &mut req)
            .map_err(|_| Error::InvalidArgument)?;
        let mut body = [0u8; osvc::MAX_SHORT_BYTES];
        let (label, _) = ipc::call_corpo(
            self.control,
            &mut self.buffer,
            osvc::label(Method::FaultDenied),
            &req[..n],
            &mut body,
            until,
        )?;
        if label == osvc::REPLY_OK {
            Ok(())
        } else {
            Err(Error::AccessDenied)
        }
    }

    /// `instance(id)` (1.6): a geração da instância viva do serviço `id`,
    /// 0 se não há nenhuma (morreu e não voltou). Com prazo, para quem
    /// pergunta em laço (o `netd` e o `memd`). Só quem provê
    /// `optimus.net.Socket`, `optimus.mem.Mem` ou `optimus.ai.Infer` recebe.
    ///
    /// # Errors
    ///
    /// Os do kernel (`TimedOut` no prazo), `AccessDenied` se o `svcmgr`
    /// recusar e `InvalidArgument` para resposta fora do protocolo.
    pub fn instance_until(&mut self, id: u32, until: u64) -> Result<u16, Error> {
        let mut req = [0u8; osvc::MAX_SHORT_BYTES];
        let n = osvc::encode_name_of(id, &mut req).map_err(|_| Error::InvalidArgument)?;
        let mut body = [0u8; osvc::MAX_SHORT_BYTES];
        let (label, m) = ipc::call_corpo(
            self.control,
            &mut self.buffer,
            osvc::label(Method::Instance),
            &req[..n],
            &mut body,
            until,
        )?;
        if label != osvc::REPLY_OK {
            return Err(Error::AccessDenied);
        }
        osvc::decode_instance(&body[..m]).map_err(|_| Error::InvalidArgument)
    }

    /// `folder(badge)` (1.7): a pasta do badge que o `svcmgr` cunhou de uma
    /// necessidade `fs:dir:`, decodificada de `out` (que precisa de
    /// [`osvc::MAX_FOLDER_BYTES`]): se aceita escrita e o caminho relativo à
    /// raiz do volume. Só o `optfs` recebe resposta.
    ///
    /// # Errors
    ///
    /// Os do kernel (`TimedOut` no prazo), `AccessDenied` se o `svcmgr`
    /// recusar e `InvalidArgument` para resposta fora do protocolo.
    pub fn folder_until<'b>(
        &mut self,
        badge: u64,
        out: &'b mut [u8],
        until: u64,
    ) -> Result<(bool, &'b str), Error> {
        let mut req = [0u8; osvc::MAX_SHORT_BYTES];
        let n = osvc::encode_folder_request(badge, &mut req).map_err(|_| Error::InvalidArgument)?;
        let (label, m) = ipc::call_corpo(
            self.control,
            &mut self.buffer,
            osvc::label(Method::Folder),
            &req[..n],
            out,
            until,
        )?;
        if label != osvc::REPLY_OK {
            return Err(Error::AccessDenied);
        }
        osvc::decode_folder(&out[..m]).map_err(|_| Error::InvalidArgument)
    }

    /// `driver(index)` (1.1): o driver `index` do conjunto compilado, com
    /// as regras de `[match]`, decodificado de `out` (que precisa de
    /// [`osvc::MAX_DRIVER_BYTES`]). Só o `devmgr` recebe resposta.
    ///
    /// # Errors
    ///
    /// Os do kernel, `AccessDenied` se o `svcmgr` recusar (fora da lista
    /// ou quem chama não é o `devmgr`) e `InvalidArgument` para resposta
    /// fora do protocolo.
    pub fn driver<'b>(&mut self, index: u16, out: &'b mut [u8]) -> Result<DriverInfo<'b>, Error> {
        let mut req = [0u8; osvc::MAX_SHORT_BYTES];
        let n = osvc::encode_driver(index, &mut req).map_err(|_| Error::InvalidArgument)?;
        let (label, m) = ipc::call_corpo(
            self.control,
            &mut self.buffer,
            osvc::label(Method::Driver),
            &req[..n],
            out,
            deadline(),
        )?;
        if label != osvc::REPLY_OK {
            return Err(Error::AccessDenied);
        }
        osvc::decode_driver_info(&out[..m]).map_err(|_| Error::InvalidArgument)
    }

    /// `driver_give(id, names)` (1.2): manda ao `svcmgr` até
    /// [`osvc::MAX_MSG_CAPS`] recursos do driver `id`, cada um com o hash
    /// do nome. O `svcmgr` recebe cópias filhas das capabilities.
    ///
    /// # Errors
    ///
    /// Os do kernel, `AccessDenied` se o `svcmgr` recusar e
    /// `InvalidArgument` acima do teto.
    pub fn driver_give(&mut self, id: u32, caps: &[(Handle, u32)]) -> Result<(), Error> {
        let mut names = [0u32; osvc::MAX_MSG_CAPS];
        let dst = names.get_mut(..caps.len()).ok_or(Error::InvalidArgument)?;
        for (n, c) in dst.iter_mut().zip(caps) {
            *n = c.1;
        }
        let mut req = [0u8; osvc::MAX_SHORT_BYTES];
        let n = osvc::encode_driver_give(id, &names[..caps.len()], &mut req)
            .map_err(|_| Error::InvalidArgument)?;
        let label = osvc::label(Method::DriverGive);
        let mut msg = ipc::monta(&mut self.buffer, label, &req[..n])?;
        msg.info.caps = u8::try_from(caps.len()).map_err(|_| Error::InvalidArgument)?;
        for (slot, c) in self.buffer.get().caps.iter_mut().zip(caps) {
            *slot = c.0.raw();
        }
        let r = ipc::call(self.control, &msg, deadline())?;
        if r.msg.label == osvc::REPLY_OK {
            Ok(())
        } else {
            Err(Error::AccessDenied)
        }
    }

    /// `driver_start(id)` (1.2): parte o driver `id` com os recursos dados.
    ///
    /// # Errors
    ///
    /// Os do kernel e `AccessDenied` se o `svcmgr` recusar.
    pub fn driver_start(&mut self, id: u32) -> Result<(), Error> {
        let mut req = [0u8; osvc::MAX_SHORT_BYTES];
        let n = osvc::encode_driver_start(id, &mut req).map_err(|_| Error::InvalidArgument)?;
        let mut body = [0u8; osvc::MAX_SHORT_BYTES];
        let (label, _) = ipc::call_corpo(
            self.control,
            &mut self.buffer,
            osvc::label(Method::DriverStart),
            &req[..n],
            &mut body,
            deadline(),
        )?;
        if label == osvc::REPLY_OK {
            Ok(())
        } else {
            Err(Error::AccessDenied)
        }
    }

    /// `driver_stop(id)` (1.3): para o driver `id` e apaga os recursos que
    /// ele tinha (ADR 0051, item 3).
    ///
    /// # Errors
    ///
    /// Os do kernel e `AccessDenied` se o `svcmgr` recusar (não é o
    /// `devmgr` ou o driver não está em `Running`).
    pub fn driver_stop(&mut self, id: u32) -> Result<(), Error> {
        let mut req = [0u8; osvc::MAX_SHORT_BYTES];
        let n = osvc::encode_driver_stop(id, &mut req).map_err(|_| Error::InvalidArgument)?;
        let mut body = [0u8; osvc::MAX_SHORT_BYTES];
        let (label, _) = ipc::call_corpo(
            self.control,
            &mut self.buffer,
            osvc::label(Method::DriverStop),
            &req[..n],
            &mut body,
            deadline(),
        )?;
        if label == osvc::REPLY_OK {
            Ok(())
        } else {
            Err(Error::AccessDenied)
        }
    }
}
