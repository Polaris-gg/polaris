# A relay for Polaris Link

Your devices reach your computer directly: on the same network, or through a private one such as Tailscale. A relay on a server of yours is for when they cannot, such as a phone on mobile data and a computer behind a router. Both connect to the relay, find a direct way to each other if there is one, and otherwise talk through it.

The relay cannot read or change what they say: that is encrypted between the two, and only paired devices get into Polaris. It does see which devices talk, from which addresses, when and how much. Who has its **token** can use it, and nothing more.

This is [`iroh-relay`](https://github.com/n0-computer/iroh/tree/v1.7.0/iroh-relay) 1.7.0 on Ubuntu 24.04 (x86_64). Replace `relay.example.com` everywhere. It needs TCP port 443 and UDP port 7842, and leaves port 80 alone. If the server has [`cloudflared`](https://developers.cloudflare.com/cloudflare-one/networks/connectors/cloudflare-tunnel/), it also works without an open port: see [_Behind a Cloudflare tunnel_](#behind-a-cloudflare-tunnel).

## 1. Name

At your DNS provider, add an `A` record for `relay.example.com` with the server's IPv4 address, and an `AAAA` record only if the server can be reached over IPv6. At Cloudflare set both to **DNS only** (gray cloud). Behind the proxy (orange) the relay gets no certificate, and UDP does not arrive.

This makes the server's address public, which a Cloudflare tunnel hides, and the name too, as certificates are listed publicly. See what else the server shows there: `sudo ss -ltnup`.

```sh
getent ahosts relay.example.com                   # the server's address, not one of Cloudflare's
sudo ss -ltnup | grep -E ':(443|7842|3340)\b'     # prints nothing: the ports are free
```

## 2. Program and user

```sh
V=1.7.0
SUM=5bae9cb4a5cc08a727d2dc8cb1572908daf1311db60daff863b60cb021f53704
F=iroh-relay-v$V-x86_64-unknown-linux-musl.tar.gz
cd "$(mktemp -d)"
curl -fLO "https://github.com/n0-computer/iroh/releases/download/v$V/$F"
echo "$SUM  $F" | sha256sum -c && tar xzf "$F" && sudo install -m 755 iroh-relay /usr/local/bin/iroh-relay
iroh-relay --version
```

```sh
sudo useradd --system --user-group --no-create-home --home-dir /var/lib/iroh-relay --shell /usr/sbin/nologin iroh-relay
```

## 3. Settings

Copy [`iroh-relay.toml`](iroh-relay.toml) and [`iroh-relay.service`](iroh-relay.service) to the server. In the folder they are in:

```sh
sudo install -d -m 755 /etc/iroh-relay
sudo install -m 640 -g iroh-relay iroh-relay.toml /etc/iroh-relay/
sudo install -m 644 iroh-relay.service /etc/systemd/system/
sudo nano /etc/iroh-relay/iroh-relay.toml         # hostname and contact
sudo sed -i "s/^access.shared_token = .*/access.shared_token = [\"$(openssl rand -hex 24)\"]/" /etc/iroh-relay/iroh-relay.toml
sudo grep shared_token /etc/iroh-relay/iroh-relay.toml
```

The last line shows the new token, which Polaris needs. Treat it as a password.

## 4. Firewall

Allow **TCP 443** and **UDP 7842** from everywhere in the firewall of your server's provider, if it has one. While `ufw` is off there is nothing to do on the server. If it is on:

```sh
sudo ufw allow 443/tcp
sudo ufw allow 7842/udp
```

Do not turn `ufw` on for this without allowing SSH first (`sudo ufw allow OpenSSH`): you would lock yourself out.

UDP 7842 is for address discovery: a device asks there what its own address looks like from outside, which it has to know to find a direct way. It works without the token, and tells everybody only their own address. If the port is closed, the relay still works, but more goes through it.

## 5. Start

```sh
sudo systemctl daemon-reload
sudo systemctl enable --now iroh-relay
systemctl status iroh-relay
journalctl -u iroh-relay -n 50
```

It gets its certificate at the first start and renews it by itself. If the log has errors with `acme` in them, look at the name and the firewall before you start it again: Let's Encrypt allows only a few failures an hour.

## 6. Check

From another machine:

```sh
curl https://relay.example.com/healthz            # {"status":"ok","version":"1.7.0",…}
```

That the token is right, and that nobody gets in without it, shows a computer with stand-in agents, from `rust/` in this repository. Type `relay` after a few seconds:

```sh
read -rs RELAY_TOKEN && export RELAY_TOKEN        # paste the token: this way it is not kept in the history
cargo run -p polaris-link --example host -- /tmp/computer https://relay.example.com                     # … Connected
RELAY_TOKEN=wrong cargo run -p polaris-link --example host -- /tmp/computer https://relay.example.com   # … Refused
```

`Away` means that the relay does not answer. For the way through it, type `pair` in the first one, and open the link on a machine in another network with the `remote` example (`rust/README.md`, _Polaris Link_).

## Behind a Cloudflare tunnel

Instead of steps 1 and 4: no open port, no certificate, and the server's address stays hidden. In exchange:

- Address discovery needs UDP, which a tunnel does not carry. Your devices find a direct way less often, and more goes through the relay.
- The connection to the relay ends at Cloudflare. What your devices say stays encrypted between the two, but Cloudflare can see what the relay sees, and the token.

The domain has to be at Cloudflare. Do step 2, and step 3 with [`iroh-relay.tunnel.toml`](iroh-relay.tunnel.toml) in place of `iroh-relay.toml` (on the server it is `/etc/iroh-relay/iroh-relay.toml` too). Then give the relay a tunnel of its own:

```sh
sudo cloudflared tunnel login                     # once on a server: choose the domain
sudo cloudflared tunnel create polaris-relay      # shows the tunnel's id
sudo install -d -m 755 /etc/cloudflared
sudo nano /etc/cloudflared/polaris-relay.yml
```

```yaml
tunnel: <id>
credentials-file: /root/.cloudflared/<id>.json

ingress:
  - hostname: relay.example.com
    service: http://127.0.0.1:3340
  - service: http_status:404
```

```sh
sudo cloudflared --config /etc/cloudflared/polaris-relay.yml tunnel route dns polaris-relay relay.example.com
```

This makes the DNS record. Look at the `tunnelID` it answers with: it has to be the new one. Without `--config` the record goes to the tunnel in `~/.cloudflared/config.yml`, if there is one, whatever the name in the command. (`--overwrite-dns` after `route dns` puts it right.)

With [`cloudflared-polaris-relay.service`](cloudflared-polaris-relay.service) from this folder:

```sh
sudo install -m 644 cloudflared-polaris-relay.service /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl enable --now iroh-relay cloudflared-polaris-relay
```

Check it as in step 6.

## Change the token

Do this when a device is lost, or a pairing link got into the wrong hands: the token is in it. Remove the device in Polaris as well.

At once: run the `sed` line of step 3 again, restart, and give Polaris the new token. The other devices then cannot use the relay until they were once on the computer's own network, or are paired again.

If nothing is lost and it can wait: put the new token beside the old one, `access.shared_token = ["old", "new"]`, and restart. Give Polaris the new one, have each device connect once, take the old one out and restart.

```sh
sudo systemctl restart iroh-relay
```

## Update

Repeat the first block of step 2 with the new version. Its checksum is beside the file on the [releases page](https://github.com/n0-computer/iroh/releases). Then `sudo systemctl restart iroh-relay`, and check as in step 6. Connections through the relay break off and come back by themselves.

## Remove everything

Take the relay out of Polaris first. Then:

```sh
sudo systemctl disable --now iroh-relay
sudo rm /etc/systemd/system/iroh-relay.service /usr/local/bin/iroh-relay
sudo rm -r /etc/iroh-relay /var/lib/iroh-relay
sudo systemctl daemon-reload
sudo userdel iroh-relay
```

Delete the DNS records and the firewall rules (`sudo ufw delete allow 443/tcp`, `sudo ufw delete allow 7842/udp`) as well. With a tunnel there are no rules, but the tunnel itself:

```sh
sudo systemctl disable --now cloudflared-polaris-relay
sudo cloudflared tunnel delete polaris-relay
sudo rm /etc/systemd/system/cloudflared-polaris-relay.service /etc/cloudflared/polaris-relay.yml
sudo systemctl daemon-reload
```
