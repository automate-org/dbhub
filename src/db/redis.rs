use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::sync::Mutex;

use super::ConnectionConfig;

#[derive(Clone, Debug)]
pub enum RedisValueView {
    String(String),
    List(Vec<String>),
    Set(Vec<String>),
    Hash(Vec<(String, String)>),
    ZSet(Vec<(String, String)>),
    Other(String),
}

#[derive(Clone, Debug)]
enum RespValue {
    Simple(String),
    Integer(i64),
    Bulk(Option<Vec<u8>>),
    Array(Option<Vec<RespValue>>),
}

impl RespValue {
    fn into_text(self) -> Option<String> {
        match self {
            RespValue::Simple(text) => Some(text),
            RespValue::Integer(value) => Some(value.to_string()),
            RespValue::Bulk(Some(bytes)) => Some(String::from_utf8_lossy(&bytes).to_string()),
            RespValue::Bulk(None) => None,
            RespValue::Array(_) => None,
        }
    }

    fn into_integer(self) -> Result<i64> {
        match self {
            RespValue::Integer(value) => Ok(value),
            RespValue::Bulk(Some(bytes)) => String::from_utf8_lossy(&bytes)
                .trim()
                .parse::<i64>()
                .map_err(|_| anyhow!("unexpected Redis integer response")),
            other => Err(anyhow!("unexpected Redis response: {other:?}")),
        }
    }
}

struct RedisConnection {
    reader: BufReader<OwnedReadHalf>,
    writer: OwnedWriteHalf,
}

impl RedisConnection {
    async fn command(&mut self, args: &[&str]) -> Result<RespValue> {
        let payload = encode_command(args);
        self.writer
            .write_all(&payload)
            .await
            .context("failed to write Redis command")?;
        self.writer
            .flush()
            .await
            .context("failed to flush Redis command")?;
        read_response(&mut self.reader).await
    }

    async fn command_batch(&mut self, commands: &[Vec<String>]) -> Result<Vec<RespValue>> {
        let mut payload = Vec::new();
        for command in commands {
            let parts: Vec<&str> = command.iter().map(String::as_str).collect();
            payload.extend_from_slice(&encode_command(&parts));
        }
        self.writer
            .write_all(&payload)
            .await
            .context("failed to write Redis commands")?;
        self.writer
            .flush()
            .await
            .context("failed to flush Redis commands")?;

        let mut responses = Vec::with_capacity(commands.len());
        for _ in commands {
            responses.push(read_response(&mut self.reader).await?);
        }
        Ok(responses)
    }
}

fn encode_command(args: &[&str]) -> Vec<u8> {
    let mut payload = Vec::new();
    payload.extend_from_slice(format!("*{}\r\n", args.len()).as_bytes());
    for arg in args {
        payload.extend_from_slice(format!("${}\r\n", arg.len()).as_bytes());
        payload.extend_from_slice(arg.as_bytes());
        payload.extend_from_slice(b"\r\n");
    }
    payload
}

async fn read_response(reader: &mut BufReader<OwnedReadHalf>) -> Result<RespValue> {
    let mut line = String::new();
    let read = reader
        .read_line(&mut line)
        .await
        .context("failed to read Redis response")?;
    if read == 0 {
        bail!("Redis connection closed");
    }
    let line = line.trim_end_matches(['\r', '\n']);
    let Some((kind, rest)) = line.split_at_checked(1) else {
        bail!("empty Redis response");
    };

    match kind {
        "+" => Ok(RespValue::Simple(rest.to_string())),
        "-" => Err(anyhow!("Redis error: {rest}")),
        ":" => Ok(RespValue::Integer(
            rest.parse().context("invalid Redis integer")?,
        )),
        "$" => {
            let length: i64 = rest.parse().context("invalid Redis bulk length")?;
            if length < 0 {
                Ok(RespValue::Bulk(None))
            } else {
                let mut buffer = vec![0u8; length as usize + 2];
                reader
                    .read_exact(&mut buffer)
                    .await
                    .context("failed to read Redis bulk payload")?;
                buffer.truncate(length as usize);
                Ok(RespValue::Bulk(Some(buffer)))
            }
        }
        "*" => {
            let count: i64 = rest.parse().context("invalid Redis array length")?;
            if count < 0 {
                Ok(RespValue::Array(None))
            } else {
                let mut items = Vec::with_capacity(count as usize);
                for _ in 0..count {
                    items.push(Box::pin(read_response(reader)).await?);
                }
                Ok(RespValue::Array(Some(items)))
            }
        }
        _ => bail!("unsupported Redis response prefix: {kind}"),
    }
}

#[derive(Clone)]
pub struct RedisClient {
    connection: Arc<Mutex<RedisConnection>>,
}

impl RedisClient {
    pub async fn connect(config: &ConnectionConfig) -> Result<Self> {
        let host = if config.host.trim().is_empty() {
            "127.0.0.1"
        } else {
            config.host.trim()
        };
        let port = if config.port == 0 { 6379 } else { config.port };
        let address = format!("{host}:{port}");
        let stream = tokio::time::timeout(Duration::from_secs(8), TcpStream::connect(&address))
            .await
            .context("Redis connection timed out")?
            .with_context(|| format!("Failed to connect to Redis at {address}"))?;
        let _ = stream.set_nodelay(true);
        let (read, write) = stream.into_split();
        let mut connection = RedisConnection {
            reader: BufReader::new(read),
            writer: write,
        };

        if !config.password.is_empty() {
            let response = if config.username.trim().is_empty() {
                connection
                    .command(&["AUTH", config.password.as_str()])
                    .await?
            } else {
                connection
                    .command(&["AUTH", config.username.trim(), config.password.as_str()])
                    .await?
            };
            if let RespValue::Simple(message) = response {
                if message != "OK" {
                    bail!("Redis AUTH failed: {message}");
                }
            }
        }

        let db = config.database.trim().parse::<u32>().unwrap_or(0);
        if db != 0 {
            let db_text = db.to_string();
            connection.command(&["SELECT", db_text.as_str()]).await?;
        }

        match connection.command(&["PING"]).await? {
            RespValue::Simple(message) if message == "PONG" => {}
            other => bail!("Unexpected Redis PING response: {other:?}"),
        }

        Ok(Self {
            connection: Arc::new(Mutex::new(connection)),
        })
    }

    pub async fn close(self) {
        let mut connection = self.connection.lock().await;
        let _ = connection.writer.shutdown().await;
    }

    #[allow(dead_code)]
    pub async fn ping(&self) -> Result<String> {
        let mut connection = self.connection.lock().await;
        let response = connection.command(&["PING"]).await?;
        response
            .into_text()
            .ok_or_else(|| anyhow!("unexpected Redis PING response"))
    }

    pub async fn scan_keys(&self, limit: usize) -> Result<Vec<String>> {
        let mut connection = self.connection.lock().await;
        let mut cursor = "0".to_string();
        let mut keys = Vec::new();
        let mut seen = HashSet::new();

        loop {
            let response = connection
                .command(&["SCAN", cursor.as_str(), "MATCH", "*", "COUNT", "200"])
                .await?;
            let RespValue::Array(Some(mut parts)) = response else {
                bail!("unexpected Redis SCAN response");
            };
            if parts.len() != 2 {
                bail!("unexpected Redis SCAN response length");
            }
            let next_keys = parts.pop().and_then(|value| match value {
                RespValue::Array(Some(items)) => Some(items),
                _ => None,
            });
            cursor = match parts.pop().and_then(RespValue::into_text) {
                Some(text) => text,
                None => "0".to_string(),
            };
            if let Some(items) = next_keys {
                for item in items {
                    if let Some(key) = item.into_text()
                        && seen.insert(key.clone())
                    {
                        keys.push(key);
                        if keys.len() >= limit {
                            break;
                        }
                    }
                }
            }
            if cursor == "0" || keys.len() >= limit {
                break;
            }
        }

        keys.sort();
        Ok(keys)
    }

    pub async fn key_types(&self, keys: &[String]) -> Result<Vec<(String, String)>> {
        let mut result = Vec::with_capacity(keys.len());
        for chunk in keys.chunks(100) {
            let commands: Vec<Vec<String>> = chunk
                .iter()
                .map(|key| vec!["TYPE".to_string(), key.clone()])
                .collect();
            let mut connection = self.connection.lock().await;
            let responses = connection.command_batch(&commands).await?;
            drop(connection);
            for (key, response) in chunk.iter().zip(responses) {
                let kind = response.into_text().unwrap_or_else(|| "unknown".into());
                result.push((key.clone(), kind));
            }
        }
        Ok(result)
    }

    pub async fn key_type(&self, key: &str) -> Result<String> {
        let mut connection = self.connection.lock().await;
        let response = connection.command(&["TYPE", key]).await?;
        response
            .into_text()
            .ok_or_else(|| anyhow!("unexpected Redis TYPE response"))
    }

    pub async fn ttl(&self, key: &str) -> Result<i64> {
        let mut connection = self.connection.lock().await;
        let response = connection.command(&["TTL", key]).await?;
        response.into_integer()
    }

    #[allow(dead_code)]
    pub async fn get(&self, key: &str) -> Result<Option<String>> {
        let mut connection = self.connection.lock().await;
        let response = connection.command(&["GET", key]).await?;
        Ok(response.into_text())
    }

    pub async fn set(&self, key: &str, value: &str) -> Result<()> {
        let mut connection = self.connection.lock().await;
        let response = connection.command(&["SET", key, value]).await?;
        match response {
            RespValue::Simple(message) if message == "OK" => Ok(()),
            other => Err(anyhow!("unexpected Redis SET response: {other:?}")),
        }
    }

    pub async fn del(&self, key: &str) -> Result<i64> {
        let mut connection = self.connection.lock().await;
        let response = connection.command(&["DEL", key]).await?;
        response.into_integer()
    }

    pub async fn value_view(&self, key: &str, kind: &str) -> Result<RedisValueView> {
        let mut connection = self.connection.lock().await;
        match kind {
            "string" => {
                let response = connection.command(&["GET", key]).await?;
                Ok(RedisValueView::String(
                    response.into_text().unwrap_or_default(),
                ))
            }
            "list" => {
                let response = connection.command(&["LRANGE", key, "0", "199"]).await?;
                Ok(RedisValueView::List(array_texts(response)))
            }
            "set" => {
                let response = connection.command(&["SMEMBERS", key]).await?;
                let mut values = array_texts(response);
                values.sort();
                Ok(RedisValueView::Set(values))
            }
            "hash" => {
                let response = connection.command(&["HGETALL", key]).await?;
                Ok(RedisValueView::Hash(array_pairs(response)))
            }
            "zset" => {
                let response = connection
                    .command(&["ZRANGE", key, "0", "199", "WITHSCORES"])
                    .await?;
                Ok(RedisValueView::ZSet(array_pairs(response)))
            }
            other => Ok(RedisValueView::Other(other.to_string())),
        }
    }
}

fn array_texts(response: RespValue) -> Vec<String> {
    match response {
        RespValue::Array(Some(items)) => {
            items.into_iter().filter_map(RespValue::into_text).collect()
        }
        _ => Vec::new(),
    }
}

fn array_pairs(response: RespValue) -> Vec<(String, String)> {
    let items = array_texts(response);
    let mut pairs = Vec::with_capacity(items.len() / 2);
    let mut iter = items.into_iter();
    while let (Some(first), Some(second)) = (iter.next(), iter.next()) {
        pairs.push((first, second));
    }
    pairs
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use tokio::io::AsyncWriteExt;

    use super::*;

    fn bulk(text: &str) -> Vec<u8> {
        format!("${}\r\n{}\r\n", text.len(), text).into_bytes()
    }

    fn resp_array(items: Vec<Vec<u8>>) -> Vec<u8> {
        let mut out = format!("*{}\r\n", items.len()).into_bytes();
        for item in items {
            out.extend_from_slice(&item);
        }
        out
    }

    async fn read_command(reader: &mut BufReader<OwnedReadHalf>) -> Option<Vec<String>> {
        let mut line = String::new();
        if reader.read_line(&mut line).await.ok()? == 0 || !line.starts_with('*') {
            return None;
        }
        let count: usize = line[1..].trim().parse().ok()?;
        let mut args = Vec::with_capacity(count);
        for _ in 0..count {
            let mut header = String::new();
            reader.read_line(&mut header).await.ok()?;
            let len: usize = header.strip_prefix('$')?.trim().parse().ok()?;
            let mut buffer = vec![0u8; len + 2];
            reader.read_exact(&mut buffer).await.ok()?;
            buffer.truncate(len);
            args.push(String::from_utf8_lossy(&buffer).to_string());
        }
        Some(args)
    }

    fn respond(args: &[String], store: &mut HashMap<String, String>) -> Vec<u8> {
        let cmd = args
            .first()
            .map(|value| value.to_ascii_uppercase())
            .unwrap_or_default();
        match cmd.as_str() {
            "PING" => b"+PONG\r\n".to_vec(),
            "AUTH" | "SELECT" => b"+OK\r\n".to_vec(),
            "SET" if args.len() >= 3 => {
                store.insert(args[1].clone(), args[2].clone());
                b"+OK\r\n".to_vec()
            }
            "GET" if args.len() >= 2 => match store.get(&args[1]) {
                Some(value) => bulk(value),
                None => b"$-1\r\n".to_vec(),
            },
            "DEL" if args.len() >= 2 => {
                let removed = i64::from(store.remove(&args[1]).is_some());
                format!(":{removed}\r\n").into_bytes()
            }
            "TYPE" if args.len() >= 2 => {
                let kind = match args[1].as_str() {
                    "listkey" => "list",
                    "setkey" => "set",
                    "hashkey" => "hash",
                    "zsetkey" => "zset",
                    key if store.contains_key(key) => "string",
                    _ => "none",
                };
                format!("+{kind}\r\n").into_bytes()
            }
            "TTL" => b":-1\r\n".to_vec(),
            "SCAN" => {
                let mut keys: Vec<String> = store.keys().cloned().collect();
                keys.sort();
                let key_items: Vec<Vec<u8>> = keys.iter().map(|key| bulk(key)).collect();
                resp_array(vec![bulk("0"), resp_array(key_items)])
            }
            "LRANGE" => resp_array(vec![bulk("a"), bulk("b")]),
            "SMEMBERS" => resp_array(vec![bulk("x"), bulk("y")]),
            "HGETALL" => resp_array(vec![bulk("f1"), bulk("v1"), bulk("f2"), bulk("v2")]),
            "ZRANGE" => resp_array(vec![bulk("m1"), bulk("1"), bulk("m2"), bulk("2")]),
            _ => b"-ERR unknown command\r\n".to_vec(),
        }
    }

    async fn start_mock_redis() -> u16 {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await;
        let listener = listener.expect("bind mock redis");
        let port = listener.local_addr().expect("mock redis addr").port();
        tokio::spawn(async move {
            let Ok((stream, _)) = listener.accept().await else {
                return;
            };
            let (read, mut write) = stream.into_split();
            let mut reader = BufReader::new(read);
            let mut store: HashMap<String, String> = HashMap::new();
            while let Some(args) = read_command(&mut reader).await {
                let response = respond(&args, &mut store);
                if write.write_all(&response).await.is_err() {
                    break;
                }
                let _ = write.flush().await;
            }
        });
        port
    }

    #[test]
    fn encodes_commands_as_resp_arrays() {
        let payload = encode_command(&["SET", "k", "v"]);
        assert_eq!(payload, b"*3\r\n$3\r\nSET\r\n$1\r\nk\r\n$1\r\nv\r\n");
    }

    #[test]
    fn redis_client_against_mock_server() {
        super::super::runtime().block_on(async {
            let port = start_mock_redis().await;
            let config = ConnectionConfig {
                name: "mock".into(),
                engine: super::super::Engine::Redis,
                database: "2".into(),
                host: "127.0.0.1".into(),
                port,
                username: String::new(),
                password: "secret".into(),
            };
            let client = RedisClient::connect(&config)
                .await
                .expect("connect mock redis");
            assert_eq!(client.ping().await.expect("ping"), "PONG");
            client.set("k1", "hello 世界").await.expect("set");
            assert_eq!(
                client.get("k1").await.expect("get").as_deref(),
                Some("hello 世界")
            );
            assert_eq!(
                client.scan_keys(100).await.expect("scan"),
                vec!["k1".to_string()]
            );
            assert_eq!(
                client.key_types(&["k1".to_string()]).await.expect("types"),
                vec![("k1".to_string(), "string".to_string())]
            );
            assert!(matches!(
                client.value_view("k1", "string").await.expect("view"),
                RedisValueView::String(value) if value == "hello 世界"
            ));
            assert!(matches!(
                client.value_view("listkey", "list").await.expect("list"),
                RedisValueView::List(items) if items == vec!["a".to_string(), "b".to_string()]
            ));
            assert!(matches!(
                client.value_view("setkey", "set").await.expect("set"),
                RedisValueView::Set(items) if items == vec!["x".to_string(), "y".to_string()]
            ));
            assert!(matches!(
                client.value_view("hashkey", "hash").await.expect("hash"),
                RedisValueView::Hash(pairs)
                    if pairs == vec![
                        ("f1".to_string(), "v1".to_string()),
                        ("f2".to_string(), "v2".to_string()),
                    ]
            ));
            assert!(matches!(
                client.value_view("zsetkey", "zset").await.expect("zset"),
                RedisValueView::ZSet(pairs)
                    if pairs == vec![
                        ("m1".to_string(), "1".to_string()),
                        ("m2".to_string(), "2".to_string()),
                    ]
            ));
            assert_eq!(client.ttl("k1").await.expect("ttl"), -1);
            assert_eq!(client.del("k1").await.expect("del"), 1);
            assert_eq!(client.get("k1").await.expect("get after del"), None);
            client.close().await;
        });
    }

    #[test]
    #[ignore = "requires a running Redis server; set DBHUB_TEST_REDIS_HOST (and optionally DBHUB_TEST_REDIS_PORT)"]
    fn redis_roundtrip() {
        let Ok(host) = std::env::var("DBHUB_TEST_REDIS_HOST") else {
            return;
        };
        let port = std::env::var("DBHUB_TEST_REDIS_PORT")
            .ok()
            .and_then(|port| port.parse::<u16>().ok())
            .unwrap_or(6379);

        super::super::runtime().block_on(async {
            let config = ConnectionConfig {
                name: "redis".into(),
                engine: super::super::Engine::Redis,
                database: "0".into(),
                host,
                port,
                username: String::new(),
                password: String::new(),
            };
            let client = RedisClient::connect(&config).await.expect("connect redis");
            assert_eq!(client.ping().await.expect("ping"), "PONG");
            client
                .set("dbhub:test:key", "hello 世界")
                .await
                .expect("set");
            assert_eq!(
                client.get("dbhub:test:key").await.expect("get").as_deref(),
                Some("hello 世界")
            );
            let keys = client.scan_keys(1000).await.expect("scan");
            assert!(keys.iter().any(|key| key == "dbhub:test:key"));
            let types = client
                .key_types(&["dbhub:test:key".to_string()])
                .await
                .expect("types");
            assert_eq!(
                types,
                vec![("dbhub:test:key".to_string(), "string".to_string())]
            );
            assert_eq!(client.del("dbhub:test:key").await.expect("del"), 1);
            client.close().await;
        });
    }
}
