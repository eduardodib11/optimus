//! Testes no host da fila de espera.

use super::*;

/// O que a fila promete a quem paga: até `KEEP` lugares ou menos de `SLACK`
/// por item.
fn dentro_do_pago<T>(q: &WaitQueue<T>) -> bool {
    q.capacity() <= KEEP || q.capacity() < SLACK * q.len()
}

#[test]
fn fifo_e_remocao_do_meio() {
    let mut q = WaitQueue::new();
    for i in 0..5 {
        q.push(i).unwrap();
    }
    assert_eq!((q.len(), q.front()), (5, Some(&0)));
    assert_eq!((q.remove(2), q.remove(9)), (Some(2), None));
    assert_eq!(q.iter().copied().collect::<Vec<_>>(), [0, 1, 3, 4]);
    assert_eq!(q.pop_front(), Some(0));
    assert_eq!(q.into_iter().collect::<Vec<_>>(), [1, 3, 4]);
}

#[test]
fn folga_paga_em_qualquer_ordem_de_entrada_e_saida() {
    let mut q = WaitQueue::new();
    let mut next = 0u32;
    // Sobe até cada pico e desce até cada vale, por saídas da frente e do
    // meio.
    for (peak, valley) in [(1, 0), (5, 1), (600, 7), (100, 99), (300, 0), (9, 2)] {
        while q.len() < peak {
            q.push(next).unwrap();
            next += 1;
            assert!(dentro_do_pago(&q), "{} em {}", q.len(), q.capacity());
        }
        while q.len() > valley {
            let before = q.len();
            let out = if before % 3 == 0 {
                q.remove(before / 2)
            } else {
                q.pop_front()
            };
            assert!(out.is_some() && q.len() == before - 1);
            assert!(dentro_do_pago(&q), "{} em {}", q.len(), q.capacity());
        }
        assert!(q.iter().is_sorted());
    }
}

/// O IPC de um servidor com poucos clientes não vai ao heap a cada mensagem.
#[test]
fn fila_curta_guarda_a_memoria() {
    let mut q = WaitQueue::new();
    q.push(1u64).unwrap();
    let room = q.capacity();
    assert_eq!(room, KEEP);
    for i in 0..100 {
        assert!(q.pop_front().is_some());
        assert_eq!(q.capacity(), room);
        q.push(i).unwrap();
    }
}
