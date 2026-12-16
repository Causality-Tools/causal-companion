# A starter model host

A model host is an address, so there is no file to write in the app: this is the setup of the host itself,
for Ollama on Linux. SGLang or vLLM is set up the same way, its server started with one model and bound to
the machine's private address, and is added by that address. The decision model has a service of its own, with its
steps, in `services/decider`.

1. **Find the machine's private address.** On a Tailscale network, `tailscale ip -4` prints it (an address in
   100.64.0.0/10); on your own network, the address your router gave it (as 192.168.x.y).
2. **Let Ollama listen there and nowhere else.** `sudo systemctl edit ollama.service`, and put in the lines of
   `ollama.service.d/override.conf` with your address in place of the placeholder. Never `0.0.0.0`: it
   answers on every network the machine joins, and Ollama checks no caller.
3. **Restart it**: `sudo systemctl restart ollama`.
4. **Check it from the app's computer**, as adding it would, saving nothing:

   ```sh
   harness check-host my-host:11434
   ```

   It finds what serves there and that it is new enough, and lists its models with their sizes and
   digests, and which are loaded now. It refuses an address that is not a host and port, a server that
   is none of Ollama, SGLang or vLLM, one too old, and a host already in the pool; and it asks, saying the
   risk, before plain HTTP to a host outside a private network (`--accept-plain-http` is the yes).
5. **Add it** in Settings, under Models, or with `harness host add my-host:11434`. Its models are measured
   as it is added.

**No private network?** Put the host behind HTTPS, with a reverse proxy holding a certificate, and add it by
its `https://` address; plain HTTP outside a private network is not encrypted, and the server checks no
caller.

**Trust for Private** is a separate, deliberate act in Settings: mark only hardware you alone control.
