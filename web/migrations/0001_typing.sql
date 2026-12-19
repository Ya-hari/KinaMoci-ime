-- 急ぎ打ちの記録。名前、メールアドレス、IP アドレスは入れない
CREATE TABLE typing_records (
  id TEXT PRIMARY KEY,            -- 参加ごとのランダムな番号。取り消すときの鍵にもなる
  received_on TEXT NOT NULL,      -- 受け取った日(UTC)。3 年で消すため
  consent_version TEXT NOT NULL,
  os TEXT NOT NULL,
  sentences TEXT NOT NULL         -- 文ごとの、読みとキーの記録(JSON)
);
CREATE INDEX typing_records_received_on ON typing_records (received_on);

-- 送りすぎを防ぐためだけの記録。1 日で消す。typing_records とは結び付けない
CREATE TABLE typing_senders (
  ip_hash TEXT NOT NULL,
  sent_at INTEGER NOT NULL
);
CREATE INDEX typing_senders_ip_hash ON typing_senders (ip_hash, sent_at);
CREATE INDEX typing_senders_sent_at ON typing_senders (sent_at);
