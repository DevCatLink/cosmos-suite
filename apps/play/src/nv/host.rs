//! Requests to a host: serverinfo, applist, launch / resume, cancel (quit app) and box art.

use std::time::Duration;

use super::cert::Identity;
use super::http::{self, Tls};
use super::xml::{self, tag};
use super::{HTTP_PORT, HTTPS_PORT, UNIQUE_ID, request_uuid};

/// What a host reports about itself.
#[derive(Clone, Debug, Default)]
pub struct ServerInfo {
    pub hostname: String,
    pub uuid: String,
    pub app_version: String,
    pub gfe_version: String,
    pub mac: String,
    pub https_port: u16,
    pub codec_support: i32,
    /// The client is paired (as far as the host knows).
    pub paired: bool,
    /// Running app id (0 = none).
    pub current_game: u32,
    pub busy: bool,
}

impl ServerInfo {
    fn parse(x: &str) -> Result<ServerInfo, String> {
        xml::check(x)?;
        let state = tag(x, "state").unwrap_or_default();
        let current_game = tag(x, "currentgame").and_then(|v| v.parse().ok()).unwrap_or(0);
        Ok(ServerInfo {
            hostname: tag(x, "hostname").unwrap_or_else(|| "PC".into()),
            uuid: tag(x, "uniqueid").unwrap_or_default(),
            app_version: tag(x, "appversion").unwrap_or_default(),
            gfe_version: tag(x, "GfeVersion").unwrap_or_default(),
            mac: tag(x, "mac").filter(|m| m != "00:00:00:00:00:00").unwrap_or_default(),
            https_port: tag(x, "HttpsPort").and_then(|v| v.parse().ok()).unwrap_or(HTTPS_PORT),
            codec_support: tag(x, "ServerCodecModeSupport").and_then(|v| v.parse().ok()).unwrap_or(0),
            paired: tag(x, "PairStatus").as_deref() == Some("1"),
            current_game,
            busy: state.ends_with("_SERVER_BUSY") || current_game != 0,
        })
    }
}

/// How to reach one host.
#[derive(Clone)]
pub struct Target<'a> {
    pub address: &'a str,
    pub id: &'a Identity,
    /// The host certificate pinned at pairing (empty = not paired: HTTP only).
    pub server_cert: &'a [u8],
    pub https_port: u16,
}

impl Target<'_> {
    fn base_query(&self) -> String { format!("uniqueid={UNIQUE_ID}&uuid={}", request_uuid()) }

    fn https(&self, path: &str, args: &str, timeout: Duration) -> Result<String, String> {
        if self.server_cert.is_empty() { return Err("Not paired with this host.".into()); }
        let q = format!("{path}?{}{}{args}", self.base_query(), if args.is_empty() { "" } else { "&" });
        let b = http::get(self.address, self.https_port, &q, Some(Tls { id: self.id, server_cert: self.server_cert }), timeout)?;
        Ok(String::from_utf8_lossy(&b).into_owned())
    }

    /// Server info over HTTPS when paired (the only way to learn the running app), else HTTP.
    pub fn server_info(&self) -> Result<ServerInfo, String> {
        if !self.server_cert.is_empty() {
            match self.https("/serverinfo", "", Duration::from_secs(5)) {
                Ok(x) => return ServerInfo::parse(&x),
                // an unpaired client gets 401: fall through to HTTP and report "not paired"
                Err(e) if e.contains("401") || e.contains("certificate") || e.contains("alert") => {}
                Err(e) => return Err(e),
            }
        }
        let q = format!("/serverinfo?{}", self.base_query());
        let b = http::get(self.address, HTTP_PORT, &q, None, Duration::from_secs(5))?;
        let mut si = ServerInfo::parse(&String::from_utf8_lossy(&b))?;
        si.paired = false;
        Ok(si)
    }

    pub fn app_list(&self) -> Result<Vec<App>, String> {
        let x = self.https("/applist", "", Duration::from_secs(10))?;
        xml::check(&x)?;
        Ok(xml::blocks(&x, "App").into_iter().filter_map(|b| Some(App {
            id: tag(b, "ID")?.parse().ok()?,
            title: tag(b, "AppTitle").unwrap_or_default(),
        })).collect())
    }

    /// PNG box art (600×800 on Sunshine).
    pub fn box_art(&self, app_id: u32) -> Result<Vec<u8>, String> {
        if self.server_cert.is_empty() { return Err("Not paired".into()); }
        let q = format!("/appasset?{}&appid={app_id}&AssetType=2&AssetIdx=0", self.base_query());
        http::get(self.address, self.https_port, &q, Some(Tls { id: self.id, server_cert: self.server_cert }), Duration::from_secs(10))
    }

    /// `/launch` (new session) or `/resume` (the app already runs). Returns the RTSP session URL
    /// when the host sends one.
    pub fn launch(&self, app_id: u32, resume: bool, p: &LaunchParams) -> Result<Option<String>, String> {
        let mut args = format!(
            "appid={app_id}&mode={}x{}x{}&additionalStates=1&sops={}&rikey={}&rikeyid={}&localAudioPlayMode={}&surroundAudioInfo={}&remoteControllersBitmap={}&gcmap={}&gcpersist=0",
            p.width, p.height, p.fps, p.sops as u8, xml::hex(&p.ri_key), p.ri_key_id, p.local_audio as u8, p.surround_info, p.gamepad_mask, p.gamepad_mask);
        if p.hdr {
            args.push_str("&hdrMode=1&clientHdrCapVersion=0&clientHdrCapSupportedFlagsInUint32=0&clientHdrCapMetaDataId=NV_STATIC_METADATA_TYPE_1&clientHdrCapDisplayData=0x0x0x0x0x0x0x0x0x0x0");
        }
        args.push_str(&p.core_params);
        let x = self.https(if resume { "/resume" } else { "/launch" }, &args, Duration::from_secs(120))?;
        xml::check(&x)?;
        let ok = if resume { tag(&x, "resume").is_some_and(|v| v != "0") } else { tag(&x, "gamesession").is_some_and(|v| v != "0") };
        if !ok { return Err(if resume { "The host couldn't resume the app." } else { "The host couldn't start the app." }.into()); }
        Ok(tag(&x, "sessionUrl0").filter(|s| !s.is_empty()))
    }

    /// `/cancel`: quit the running app on the host.
    pub fn quit_app(&self) -> Result<(), String> {
        let x = self.https("/cancel", "", Duration::from_secs(30))?;
        xml::check(&x)?;
        if tag(&x, "cancel").is_some_and(|v| v == "0") { return Err("The host refused to quit the app (another device may have started it).".into()); }
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub struct App { pub id: u32, pub title: String }

pub struct LaunchParams {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub sops: bool,
    pub ri_key: [u8; 16],
    pub ri_key_id: i32,
    pub local_audio: bool,
    pub surround_info: i32,
    pub gamepad_mask: u16,
    pub hdr: bool,
    /// moonlight-common-c's own launch parameters (LiGetLaunchUrlQueryParameters).
    pub core_params: String,
}
