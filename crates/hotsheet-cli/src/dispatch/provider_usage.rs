//! Forward the documented rate-limit measurements of a response already received.

use std::io::Read;
use std::path::Path;

use anyhow::{Result, anyhow, bail};
use clap::Subcommand;
use hotsheet_aitools::api_throughput::{self, ApiProvider, MAX_HEADERS};
use hotsheet_ticketing::provider_usage::api::{ApiThroughputReport, valid_api_binding};

const MAX_HEADER_BLOCK: u64 = 64 * 1024;

#[derive(Subcommand)]
pub(crate) enum ProviderUsageCmd {
    /// Read captured response headers from stdin and record their rate-limit measurements.
    Observe {
        /// API provider (anthropic or openai).
        #[arg(long)]
        provider: String,
        /// Opaque local binding label for the credential context.
        #[arg(long)]
        binding: String,
    },
}

pub(crate) fn run(cmd: ProviderUsageCmd, store: &Path) -> Result<()> {
    let ProviderUsageCmd::Observe { provider, binding } = cmd;
    let mut input = Vec::new();
    std::io::stdin()
        .lock()
        .take(MAX_HEADER_BLOCK + 1)
        .read_to_end(&mut input)?;
    let body = observation(&provider, binding, &input)?;
    let observed = super::server::host_json_with_body(
        store,
        "POST",
        "host-health/provider-usage/api-throughput",
        Some(&serde_json::to_value(body)?),
    )?;
    println!("{}", serde_json::to_string_pretty(&observed)?);
    Ok(())
}

fn observation(provider_name: &str, binding: String, input: &[u8]) -> Result<ApiThroughputReport> {
    let provider = ApiProvider::parse(provider_name)
        .ok_or_else(|| anyhow!("provider must be anthropic or openai"))?;
    if !valid_api_binding(&binding) {
        bail!("use an opaque binding of 1 to 64 letters, digits, hyphens or underscores");
    }
    if u64::try_from(input.len())? > MAX_HEADER_BLOCK {
        bail!("response header block exceeds 64 KiB");
    }
    let text = std::str::from_utf8(input).map_err(|_| anyhow!("response headers must be UTF-8"))?;
    let mut headers = Vec::new();
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        if line.starts_with("HTTP/") {
            headers.clear();
        } else if line.is_empty() && !lines.peek().is_some_and(|next| next.starts_with("HTTP/")) {
            break;
        } else if let Some((name, value)) = line.split_once(':')
            && api_throughput::is_valid_header(provider, name, value)
        {
            headers.push((name.trim().to_ascii_lowercase(), value.trim().to_owned()));
            if headers.len() > MAX_HEADERS {
                bail!("at most {MAX_HEADERS} rate-limit headers may be reported");
            }
        }
    }
    if headers.is_empty() {
        bail!("no valid rate-limit header");
    }
    Ok(ApiThroughputReport {
        provider: provider_name.to_owned(),
        binding,
        headers,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hs2_cajy7q_forwards_only_valid_final_response_headers() {
        let input = b"HTTP/1.1 100 Continue\r\nX-RateLimit-Limit-Requests: 4\r\n\r\n\
            HTTP/2 429\r\nX-RateLimit-Remaining-Requests: 2\r\n\
            Set-Cookie: synthetic\r\nX-RateLimit-Limit-Tokens: synthetic\r\n\
            X-RateLimit-Limit-Unknown-Account: 44\r\nRetry-After: 8\r\n\r\n\
            X-RateLimit-Limit-Tokens: 10\r\n";
        let report = observation("openai", "fixture".to_owned(), input).unwrap();
        assert_eq!(
            report.headers,
            [
                ("x-ratelimit-remaining-requests".to_owned(), "2".to_owned()),
                ("retry-after".to_owned(), "8".to_owned())
            ]
        );
    }
}
