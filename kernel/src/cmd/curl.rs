// A network command is visible only on shells granted a fetch handler.
use super::parts::{
    curl_args::{Options, Scan, Scanner, Value},
    curl_body::{Body, CookieJar, Request},
    curl_out::{Finish, Reply},
};
use super::{finish_frame, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBytes,
    KChunks, KVec, Outcome};
use crate::fiber::FetchRequest;
use crate::util::str_in;

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "curl",
    kind: CommandKind::Network,
    flags: &[],
    start,
}];

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    finish_frame(ctx, Curl::Scan(Scanner::default(), Options::new(args)))
}

enum Curl {
    Scan(Scanner, Options),
    Prepare(Body, Options),
    Waiting(Option<Value>, Options),
    Output(Option<CookieJar>, Finish),
    Done,
}

fn send(ctx: &mut CmdCtx<'_>, opts: &Options, mut req: Request) -> Result<CmdPoll, Fail> {
    let url = core::str::from_utf8(&req.url).map_err(|_| Fail::Arguments)?;
    let mut call = FetchRequest::new(req.method, str_in(url, ctx.live_budget())?, req.data);
    // Move the headers into the wire request in their original order.
    req.headers.reverse();
    while let Some((name, value)) = req.headers.pop() {
        call.header(name, value)?;
    }
    call.settings.follow_redirects = opts.follow_redirects;
    call.settings.max_redirects = opts.max_redirects;
    let positive = |ms: &u32| *ms > 0;
    if let Some(ms) = opts.max_time_ms.filter(positive).or(opts.connect_timeout_ms.filter(positive)) {
        call.settings.timeout_ms = ms;
    }
    Ok(CmdPoll::Host(call.stage(ctx.fiber)?))
}

impl CmdFrame for Curl {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        if let Self::Scan(scanner, opts) = self {
            match scanner.poll(ctx, opts)? {
                Scan::Exit(code) => return Ok(CmdPoll::Done(code)),
                Scan::Yield => return Ok(CmdPoll::Yield),
                Scan::Ready => {}
            }
            let body = Body::new(ctx, opts)?;
            let Self::Scan(_, opts) = core::mem::replace(self, Self::Done) else { return Err(Fail::Work) };
            *self = Self::Prepare(body, opts);
        }
        if let Self::Prepare(body, opts) = self {
            if let Some(poll) = body.poll(ctx, opts, outcome.take())? { return Ok(poll); }
            let Self::Prepare(body, opts) = core::mem::replace(self, Self::Done) else { return Err(Fail::Work) };
            let poll = send(ctx, &opts, body.request)?;
            *self = Self::Waiting(body.jar, opts);
            return Ok(poll);
        }
        if let Self::Waiting(..) = self {
            let Self::Waiting(dest, opts) = core::mem::replace(self, Self::Done) else { return Err(Fail::Work) };
            // Both consumers must capture borrowed headers before the next suspension.
            let (jar, reply) = match outcome.take() {
                Some(Outcome::FetchReply(r)) => {
                    let head = &r.head;
                    (CookieJar::capture(ctx, &opts, dest, head.headers)?, Reply::Http {
                        status: head.status, text: head.status_text, url: head.url, headers: head.headers,
                    })
                }
                Some(Outcome::FetchError(e)) => (None, Reply::Failed(e.code, e.detail)),
                Some(Outcome::Denied) => (None, Reply::Failed("access-denied", b"Network access denied")),
                _ => return Err(Fail::Work),
            };
            let empty = KChunks::new_in(ctx.live_budget());
            let bytes = core::mem::replace(&mut ctx.fiber.body, empty);
            *self = Self::Output(jar, Finish::new(ctx, opts, reply, bytes)?);
        }
        let Self::Output(jar, finish) = self else { return Err(Fail::Work) };
        if let Some(write) = jar {
            if let Some(poll) = write.poll(ctx, outcome.take())? { return Ok(poll); }
            *jar = None;
        }
        finish.poll(ctx, outcome)
    }
}
