//! Client requests the service hands back to the platform loop because they
//! touch what the loop owns: the config file and start-at-login.

use openperiph_ipc::{Reply, Request};
use tracing::warn;

use crate::config::{self, Config, Paths};
use crate::ipc::Responder;
use crate::service::Service;

/// Answer one client request. Returns true if the tray may need a redraw.
pub fn client_request(
    service: &mut Service,
    config: &mut Config,
    paths: &Paths,
    request: Request,
    reply: Responder,
) -> bool {
    let Some((request, reply)) = service.request(request, reply) else {
        return false;
    };
    match request {
        Request::GetConfig => {
            reply.ok(Reply::Config {
                config: config.clone(),
            });
            false
        }
        Request::SetConfig { config: new } => {
            if new.start_at_login != config.start_at_login {
                if let Err(e) = crate::platform::set_start_at_login(new.start_at_login) {
                    reply.err(format!("Couldn't change start with Windows: {e:#}"));
                    return false;
                }
            }
            let mut new = new;
            new.low_battery_percent = new.low_battery_percent.min(100);
            service.set_alerts(new.low_battery_percent, new.notifications);
            *config = new;
            if let Err(e) = config::save(config, &paths.config_file()) {
                warn!("saving config: {e:#}");
                reply.err(format!("Couldn't save the settings: {e:#}"));
            } else {
                reply.ok(Reply::Done);
            }
            service.config_changed(config);
            true
        }
        Request::Rescan => {
            service.scan_all();
            reply.ok(Reply::Done);
            true
        }
        other => {
            reply.err(format!("unsupported request {other:?}"));
            false
        }
    }
}
