#!/usr/bin/env python3
"""What a person does in Dokploy, over its API. State is in the file $STATE.
  signup | create <name> <git url> <tag> <env file> <host> | deploy <name> [<tag> <env file>]
  domain <name> <host>|none [<service> <port>] | second <name> <host> <service> <port> | foreign | old <host> | schedule <file with the script>"""
import http.cookiejar, json, os, sys, time, urllib.error, urllib.request

BASE, STATE = "http://127.0.0.1:3000", os.environ["STATE"]
# Behind a tunnel, the domains have none.
HTTPS = os.environ.get("HTTPS") != "no"
state = json.load(open(STATE)) if os.path.exists(STATE) else {}


def call(path, body=None):
    headers = {"content-type": "application/json", "origin": BASE, "cookie": state.get("cookie", "")}
    request = urllib.request.Request(BASE + path, None if body is None else json.dumps(body).encode(), headers)
    try:
        answer = urllib.request.urlopen(request, timeout=120)
    except urllib.error.HTTPError as error:
        sys.exit(f"{path}: {error.code} {error.read()[:600]}")
    if cookies := answer.headers.get_all("set-cookie"):
        state["cookie"] = "; ".join(cookie.split(";")[0] for cookie in cookies)
    return json.loads(answer.read() or b"null")


def do(name, /, **values):
    return call(f"/api/trpc/{name}", {"json": values})["result"]["data"]["json"]


def ask(name, /, **values):
    query = urllib.parse.quote(json.dumps({"json": values}))
    return call(f"/api/trpc/{name}?input={query}")["result"]["data"]["json"]


def deploy(stack):
    before = len(ask("compose.one", composeId=stack)["deployments"])
    do("compose.deploy", composeId=stack)
    for _ in range(300):
        time.sleep(2)
        now = ask("compose.one", composeId=stack)
        if len(now["deployments"]) > before and now["composeStatus"] in ("done", "error"):
            last = max(now["deployments"], key=lambda deployment: deployment["createdAt"])
            if now["composeStatus"] == "error":
                print(open(last["logPath"]).read()[-3000:], file=sys.stderr)
                sys.exit("the deployment failed")
            return last["logPath"]
    sys.exit("the deployment did not end")


match sys.argv[1:]:
    case ["signup"]:
        call("/api/auth/sign-up/email", {"email": "someone@example.com", "password": "Correct horse battery 42!", "name": "Some", "lastName": "One"})
        project = do("project.create", name="test", description="")
        state["environment"] = project["environment"]["environmentId"]
    case ["create", name, url, tag, env, host]:
        stack = do("compose.create", name=name, description="", appName=name, environmentId=state["environment"], composeType="docker-compose")
        state[name] = stack["composeId"]
        do("compose.update", composeId=stack["composeId"], sourceType="git", customGitUrl=url, customGitBranch=tag,
           composePath=f"deploy/{os.environ.get('FORM', 'compose')}.yml", env=open(env).read())
        do("domain.create", composeId=stack["composeId"], domainType="compose", serviceName="gate" if "gate" in os.environ.get("FORM", "") else "app", host=host, port=8000,
           https=HTTPS, certificateType="none", path="/")
        print(stack["appName"])
    case ["deploy", name, *change]:
        if change:
            do("compose.update", composeId=state[name], customGitBranch=change[0], env=open(change[1]).read())
        print(deploy(state[name]))
    case ["domain", name, host, *to]:
        for domain in ask("domain.byComposeId", composeId=state[name]):
            do("domain.delete", domainId=domain["domainId"])
        if host != "none":
            service, port = to or ["app", 8000]
            do("domain.create", composeId=state[name], domainType="compose", serviceName=service, host=host, port=int(port), https=HTTPS, certificateType="none", path="/")
    case ["second", name, host, service, port]: # One more, next to the others.
        do("domain.create", composeId=state[name], domainType="compose", serviceName=service, host=host, port=int(port), https=HTTPS, certificateType="none", path="/")
    case ["old", host]:
        # What answers in place of PostHog: 200 and its own header, to everything.
        config = 'server { listen 8000; location / { add_header x-who old; return 200 "{}"; } }'
        service = {"image": "mirror.gcr.io/library/nginx:1.29-alpine", "command": ["sh", "-c", f"echo '{config}' > /etc/nginx/conf.d/default.conf && exec nginx -g 'daemon off;'"]}
        file = json.dumps({"services": {"web": service}})
        stack = do("compose.create", name="old", description="", appName="old", environmentId=state["environment"], composeType="docker-compose", composeFile=file, sourceType="raw")
        state["old"] = stack["composeId"]
        do("compose.update", composeId=stack["composeId"], sourceType="raw", composeFile=file)
        do("domain.create", composeId=stack["composeId"], domainType="compose", serviceName="web", host=host, port=8000, https=HTTPS, certificateType="none", path="/")
        deploy(stack["composeId"])
    case ["foreign"]:
        # Another product, whose databases have the usual names in the shared network.
        service = {"image": "busybox:1.37", "command": "sh -c 'while true; do nc -l -p 5432 -e echo foreign; done'", "networks": ["dokploy-network"]}
        file = {"services": {"postgres": service, "clickhouse": service}, "networks": {"dokploy-network": {"external": True}}}
        stack = do("compose.create", name="foreign", description="", appName="foreign", environmentId=state["environment"],
                   composeType="docker-compose", composeFile=json.dumps(file), sourceType="raw")
        do("compose.update", composeId=stack["composeId"], sourceType="raw", composeFile=json.dumps(file))
        deploy(stack["composeId"])
    case ["schedule", script]:
        schedule = do("schedule.create", name="backup", cronExpression="15 3 * * *", command="", shellType="bash",
                      scheduleType="dokploy-server", script=open(script).read())
        last = do("schedule.runManually", scheduleId=schedule["scheduleId"])
        print(open(last["logPath"]).read()[-3000:])
        if last["status"] != "done":
            sys.exit(f"the job is {last['status']}")
json.dump(state, open(STATE, "w"))
