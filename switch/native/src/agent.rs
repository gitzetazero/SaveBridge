//! The agent, for the thread that attends the network.

use alloc::{boxed::Box, string::String, vec::Vec};
use core::{
    ffi::{c_char, c_int},
    mem,
    ptr::null_mut,
    slice,
};

use savebridge_console::{Board, Config, Loaded, Store};
use savebridge_link::{Agent, Identity, Key, Told, discovery};

use crate::sys::{Shared, Socket, Sys, now_ms, random, text};

/// What the screen asks of the agent.
#[cfg_attr(not(feature = "app"), expect(dead_code))]
pub enum Order {
    Pair,
    CancelPairing,
    Forget,
    SetGame { title: u64, on: bool },
    SetNotices(bool),
}

/// What the agent tells the screen, besides the [`Board`].
pub struct Desk {
    pub orders: Vec<Order>,
    /// The code, and when it ends in the clock that never goes back.
    pub code: Option<(String, u64)>,
    pub disabled: Vec<u64>,
    pub notices: bool,
    pub open: Option<u64>,
    /// The settings were damaged, so the PC must be linked again.
    pub damaged: bool,
    /// Something could not be written, with the console's error.
    pub trouble: Option<u32>,
}

pub static BOARD: Shared<Board> = Shared::new(Board {
    peer: None,
    games: Vec::new(),
    progress: None,
    seen_ms: None,
});

pub static DESK: Shared<Desk> = Shared::new(Desk {
    orders: Vec::new(),
    code: None,
    disabled: Vec::new(),
    notices: true,
    open: None,
    damaged: false,
    trouble: None,
});

pub struct SbAgent {
    agent: Agent<Store<Sys>>,
    public: Key,
    code: Option<String>,
    /// The copies that were already told.
    known: Option<i64>,
    received: u32,
}

fn new(name: String) -> Option<SbAgent> {
    let mut sys = Sys::new(&BOARD);
    let fresh = Identity::generate(random).ok()?;
    let (config, loaded) = Config::load(&mut sys, *fresh.private()).ok()?;
    let identity = Identity::from_private(config.identity).ok()?;
    let public = *identity.public();
    let peer = config.peer.as_ref().map(|p| p.key);
    let enabled = config.enabled();
    let (disabled, notices) = (config.disabled.clone(), config.notices);
    DESK.with(|d| {
        (d.disabled, d.notices) = (disabled, notices);
        d.damaged = loaded == Loaded::Damaged;
    });
    let store = Store::new(sys, config);
    let agent = Agent::new(store, identity, name, peer, enabled, random);
    let mut new = SbAgent {
        agent,
        public,
        code: None,
        known: None,
        received: 0,
    };
    new.known = new.last_received();
    Some(new)
}

impl SbAgent {
    fn last_received(&self) -> Option<i64> {
        BOARD.with(|b| {
            let moved = b.games.iter().filter_map(|g| g.moved);
            let received = moved.filter(|m| m.0 == Told::Received);
            received.map(|m| m.1).max()
        })
    }

    fn obey(&mut self, order: Order) -> Result<(), u32> {
        match order {
            Order::Pair => self.code = Some(self.agent.begin_pairing()),
            Order::CancelPairing => self.agent.cancel_pairing(),
            Order::Forget => {
                self.agent.cancel_pairing();
                // It is forgotten here even if the card cannot be written.
                self.agent.forget_peer().map_err(|_| 1u32)?;
            }
            Order::SetGame { title, on } => {
                self.agent.console().configure(|c| {
                    c.disabled.retain(|t| *t != title);
                    if !on {
                        c.disabled.push(title);
                    }
                })?;
                let enabled = self.agent.console().config().enabled();
                self.agent.set_enabled(enabled);
            }
            Order::SetNotices(on) => self.agent.console().configure(|c| c.notices = on)?,
        }
        Ok(())
    }

    fn tick(&mut self) {
        let orders = DESK.with(|d| mem::take(&mut d.orders));
        let mut trouble = None;
        for order in orders {
            trouble = self.obey(order).err().or(trouble);
        }
        let left = self.agent.pairing_left_ms();
        if left.is_none() {
            self.code = None;
        }
        let code = self.code.clone().zip(left.map(|left| now_ms() + left));
        let open = self.agent.console().platform().watch();
        let config = self.agent.console().config();
        let (disabled, notices) = (config.disabled.clone(), config.notices);
        let linked = self.agent.peer().is_some();
        DESK.with(|d| {
            (d.code, d.disabled, d.notices, d.open) = (code, disabled, notices, open);
            d.damaged &= !linked;
            d.trouble = trouble.or(d.trouble);
        });
    }

    fn serve(&mut self, socket: c_int) {
        // An error ends this connection only, and the PC tries again.
        let _ = self.agent.serve(Socket(socket));
        let last = self.last_received();
        if last > self.known {
            self.received += 1;
        }
        self.known = last;
        self.tick();
    }
}

/// # Safety
/// `name` ends in zero.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sb_agent_new(name: *const c_char) -> *mut SbAgent {
    // SAFETY: promised by the caller.
    let name = unsafe { text(name) }.unwrap_or_default();
    new(name).map_or(null_mut(), |a| Box::into_raw(Box::new(a)))
}

/// # Safety
/// `a` comes from `sb_agent_new` and is not used again. As in the rest of the
/// functions, only one thread uses it.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sb_agent_free(a: *mut SbAgent) {
    if !a.is_null() {
        // SAFETY: promised by the caller.
        drop(unsafe { Box::from_raw(a) });
    }
}

/// # Safety
/// `a` comes from `sb_agent_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sb_agent_tick(a: *mut SbAgent) {
    // SAFETY: promised by the caller.
    unsafe { &mut *a }.tick();
}

/// # Safety
/// `a` comes from `sb_agent_new`, `query` has `len` bytes and `out` has 64.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sb_agent_answer(
    a: *mut SbAgent,
    query: *const u8,
    len: u32,
    out: *mut u8,
) -> u32 {
    // SAFETY: promised by the caller.
    let (a, query, out) = unsafe {
        (
            &*a,
            slice::from_raw_parts(query, len as usize),
            slice::from_raw_parts_mut(out, 64),
        )
    };
    match discovery::answer(query, &a.public) {
        Some(answer) if answer.len() <= out.len() => {
            out[..answer.len()].copy_from_slice(&answer);
            answer.len() as u32
        }
        _ => 0,
    }
}

/// # Safety
/// `a` comes from `sb_agent_new` and `socket` is open.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sb_agent_serve(a: *mut SbAgent, socket: c_int) {
    // SAFETY: promised by the caller.
    unsafe { &mut *a }.serve(socket);
}

/// # Safety
/// `a` comes from `sb_agent_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sb_agent_linked(a: *const SbAgent) -> bool {
    // SAFETY: promised by the caller.
    unsafe { &*a }.agent.peer().is_some()
}

/// # Safety
/// `a` comes from `sb_agent_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sb_agent_notices(_: *const SbAgent) -> bool {
    DESK.with(|d| d.notices)
}

/// # Safety
/// `a` comes from `sb_agent_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sb_agent_received(a: *mut SbAgent) -> u32 {
    // SAFETY: promised by the caller.
    mem::take(&mut unsafe { &mut *a }.received)
}

/// # Safety
/// `a` comes from `sb_agent_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sb_agent_seen(_: *const SbAgent, since_ms: u64) -> bool {
    BOARD.with(|b| b.seen_ms.is_some_and(|at| at >= since_ms))
}
