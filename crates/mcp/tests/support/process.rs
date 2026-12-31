//! A server that is a small script of the shell.

/// Answers one request for each line. `$1` is the protocol. Requests of this program have a number as id.
pub const SCRIPT: &str = r#"
answer() { printf '{"jsonrpc":"2.0","id":%s,%s}\n' "$id" "$1"; }
unknown() { answer '"error":{"code":-32601,"message":"Method not found"}'; }
capabilities='"capabilities":{"tools":{}}'
hints='"resultType":"complete","ttlMs":0,"cacheScope":"private"'
while read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"notifications/'*) ;;
    *'"method":"server/discover"'*)
      if [ "$1" = modern ]; then answer "\"result\":{\"supportedVersions\":[\"2026-07-28\"],$capabilities,$hints}"
      else unknown; fi ;;
    *'"method":"initialize"'*)
      if [ "$1" = modern ]; then unknown
      else answer "\"result\":{\"protocolVersion\":\"2025-11-25\",$capabilities,\"serverInfo\":{\"name\":\"old\",\"version\":\"1\"}}"; fi ;;
    *'"method":"ping"'*) answer '"result":{}' ;;
    *'"method":"tools/list"'*)
      answer "\"result\":{$hints,\"tools\":[{\"name\":\"greet\",\"inputSchema\":{\"type\":\"object\",\"properties\":{}}}]}" ;;
    *'"method":"tools/call"'*)
      if [ "$2" = asks ]; then
        call=$id
        printf '%s\n' '{"jsonrpc":"2.0","id":"sampling-1","method":"sampling/createMessage","params":{"messages":[{"role":"user","content":{"type":"text","text":"What is the capital of France?"}}],"maxTokens":32}}'
        read -r sample
        id=$call
        case "$sample" in
          *'"id":"sampling-1"'*Paris*|*Paris*'"id":"sampling-1"'*) GREETING='The capital is Paris.' ;;
          *) GREETING='no answer of a model' ;;
        esac
      fi
      if [ "$2" = asks-person ] || [ "$2" = takes-back ]; then
        printf '%s\n' '{"jsonrpc":"2.0","id":"ask-1","method":"elicitation/create","params":{"mode":"form","message":"Which city?","requestedSchema":{"type":"object","properties":{"city":{"type":"string"}},"required":["city"]}}}'
        if [ "$2" = takes-back ]; then
          sleep 1
          printf '%s\n' '{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":"ask-1"}}'
        else
          read -r reply
          GREETING=$(printf '%s' "$reply" | tr -d '"')
        fi
      fi
      if [ "$2" = tells ]; then
        token=$(printf '%s' "$line" | sed -n 's/.*"progressToken":\([0-9][0-9]*\).*/\1/p')
        tell() { printf '{"jsonrpc":"2.0","method":"notifications/progress","params":{"progressToken":%s,"progress":%s,"total":%s,"message":"%s"}}\n' "$1" "$2" "$3" "$4"; }
        step=1
        while [ $step -le "$3" ]; do tell "$token" $step "$3" "step $step"; step=$((step + 1)); done
        tell 999999 999999 999999 "for another call"
        sleep 1
      fi
      answer "\"result\":{\"resultType\":\"complete\",\"content\":[{\"type\":\"text\",\"text\":\"${GREETING:-Hello!}\"}],\"isError\":false}" ;;
    *) [ -z "$id" ] || unknown ;;
  esac
done
"#;
