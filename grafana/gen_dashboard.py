#!/usr/bin/env python3
"""Generates the "OpenBSD Firewall Performance" dashboard (JSON + GrafanaDashboard CR)."""
import json, sys

DS = {"type": "prometheus", "uid": "PBFA97CFB590B2093"}
I = 'instance=~"$instance"'
IQ = I + ',interface=~"$interface",queue=~"$queue"'
IF = I + ',interface=~"$interface"'
R = "$__rate_interval"

panels = []
y = 0
pid = 0


def nid():
    global pid
    pid += 1
    return pid


def row(title):
    global y
    panels.append({"type": "row", "title": title, "id": nid(), "collapsed": False,
                   "gridPos": {"h": 1, "w": 24, "x": 0, "y": y}, "panels": []})
    y += 1


def place(w, h, x):
    return {"h": h, "w": w, "x": x, "y": y}


def ts(title, targets, unit="short", w=12, x=0, h=8, desc="", stack=False, min0=True,
       thresholds=None, overrides=None, draw="line"):
    custom = {"lineWidth": 1, "fillOpacity": 10 if not stack else 40, "showPoints": "never",
              "spanNulls": False, "drawStyle": draw,
              "stacking": {"mode": "normal" if stack else "none", "group": "A"}}
    d = {"unit": unit, "custom": custom}
    if min0:
        d["min"] = 0
    if thresholds:
        custom["thresholdsStyle"] = {"mode": "line"}
        d["thresholds"] = {"mode": "absolute", "steps": thresholds}
    p = {"type": "timeseries", "title": title, "id": nid(), "datasource": DS, "description": desc,
         "gridPos": place(w, h, x), "interval": "5s",
         "fieldConfig": {"defaults": d, "overrides": overrides or []},
         "options": {"legend": {"displayMode": "table", "placement": "right", "calcs": ["lastNotNull", "max"]},
                     "tooltip": {"mode": "multi", "sort": "desc"}},
         "targets": [dict(t, refId=chr(65 + i), datasource=DS) for i, t in enumerate(targets)]}
    panels.append(p)
    return p


def state(title, targets, mappings, w=12, x=0, h=8, desc=""):
    panels.append({"type": "state-timeline", "title": title, "id": nid(), "datasource": DS,
                   "description": desc, "gridPos": place(w, h, x), "interval": "5s",
                   "fieldConfig": {"defaults": {"mappings": mappings, "color": {"mode": "thresholds"},
                                                "thresholds": {"mode": "absolute", "steps": [
                                                    {"color": "green", "value": None},
                                                    {"color": "red", "value": 1}]}},
                                   "overrides": []},
                   "options": {"showValue": "never", "mergeValues": True, "rowHeight": 0.8,
                               "legend": {"showLegend": False}},
                   "targets": [dict(t, refId=chr(65 + i), datasource=DS) for i, t in enumerate(targets)]})


def stat(title, expr, w=6, x=0, h=4, unit="short", steps=None, desc="", mappings=None, legend=""):
    panels.append({"type": "stat", "title": title, "id": nid(), "datasource": DS, "description": desc,
                   "gridPos": place(w, h, x),
                   "fieldConfig": {"defaults": {"unit": unit, "mappings": mappings or [],
                                                "thresholds": {"mode": "absolute", "steps": steps or [
                                                    {"color": "green", "value": None}]}},
                                   "overrides": []},
                   "options": {"reduceOptions": {"calcs": ["lastNotNull"]}, "colorMode": "background",
                               "graphMode": "none", "textMode": "value_and_name"},
                   "targets": [{"expr": expr, "legendFormat": legend, "refId": "A", "datasource": DS}]})


def t(expr, legend):
    return {"expr": expr, "legendFormat": legend}


QL = "{{interface}} q{{queue}}"
BOOL = [{"type": "value", "options": {"0": {"text": "no", "color": "green"},
                                      "1": {"text": "YES", "color": "red"}}}]

# --- Stall detection -------------------------------------------------------
row("TX queue stall detection")
stat("Queues stalled now", f"sum(openbsd_net_txq_stall_active{{{I}}}) or vector(0)", w=4, x=0,
     steps=[{"color": "green", "value": None}, {"color": "red", "value": 1}],
     desc="Queues the exporter currently considers persistently stalled: qlen==maxqlen, no ifq dequeue and no NIC transmit (QPTC) progress, qdrops rising, held for the hold time (default 45s).")
stat("Stall incidents (range)", f"sum(increase(openbsd_net_txq_stall_incidents_total{{{I}}}[$__range]))", w=4, x=4,
     steps=[{"color": "green", "value": None}, {"color": "orange", "value": 1}])
stat("Uptime", f"openbsd_net_system_uptime_seconds{{{I}}}", w=4, x=8, unit="s")
stat("Kernel", f"openbsd_net_system_kernel_info{{{I}}}", w=12, x=12, legend="#{{build}} {{build_date}}",
     desc="kern.version of the running kernel; use this to compare recurrence across snapshots.",
     mappings=[{"type": "value", "options": {"1": {"text": " "}}}])
y += 4
state("21a. Stall state by queue", [t(f"openbsd_net_txq_stall_active{{{IQ}}}", QL)], BOOL, w=12, x=0,
      desc="Red while a queue is detected as stalled.")
ts("21b. Stall duration / pre-stall condition time", [
    t(f"openbsd_net_txq_stall_duration_seconds{{{IQ}}}", "stalled " + QL),
    t(f"openbsd_net_txq_stall_candidate_seconds{{{IQ}}}", "conditions holding " + QL)], unit="s", x=12,
   desc="Candidate time rises while stall conditions hold but before the hold threshold; duration counts from the last sample that showed progress.")
y += 8

# --- TX queues -----------------------------------------------------------------
row("Transmit: ifq enqueue vs NIC transmit")
ts("1. TX ifq length (qlen)", [
    t(f"openbsd_net_ifq_tx_qlen{{{IQ}}}", QL),
    t(f"max by (interface) (openbsd_net_ifq_tx_maxqlen{{{IF}}})", "{{interface}} maxqlen")],
   unit="none", x=0, desc="kstat <if>:0:txq:<q> qlen. The dashed red line is maxqlen (queue capacity); a queue pinned on it is full.",
   overrides=[{"matcher": {"id": "byRegexp", "options": ".*maxqlen$"},
               "properties": [
                   {"id": "color", "value": {"mode": "fixed", "fixedColor": "red"}},
                   {"id": "custom.lineStyle", "value": {"fill": "dash", "dash": [10, 10]}},
                   {"id": "custom.fillOpacity", "value": 0},
                   {"id": "custom.lineWidth", "value": 2},
                   {"id": "custom.hideFrom", "value": {"tooltip": True, "viz": False, "legend": False}}]}])
ts("2. TX queue utilization (qlen / maxqlen)", [
    t(f"openbsd_net_ifq_tx_qlen{{{IQ}}} / openbsd_net_ifq_tx_maxqlen{{{IQ}}}", QL)],
   unit="percentunit", x=12,
   thresholds=[{"color": "green", "value": None}, {"color": "yellow", "value": 0.5}, {"color": "red", "value": 0.95}])
y += 8
ts("3. ifq TX enqueues/s", [t(f"rate(openbsd_net_ifq_tx_packets_total{{{IQ}}}[{R}])", QL)],
   unit="pps", x=0, desc="kstat <if>:0:txq:<q> packets: mbufs accepted by ifq_enqueue(), counted at enqueue, before the start routine dequeues them onto the TX ring. Rejected enqueues count as qdrops.")
ts("4. NIC TX packets/s (hardware counter)", [t(f"rate(openbsd_net_nic_txq_packets_total{{{IQ}}}[{R}])", QL)],
   unit="pps", x=12, desc="kstat <if>:0:ix-txq:<q>: the MAC's per-queue transmit counter QPTC, read by ix every 1s. Frames the hardware sent on the wire from this queue. It does not show txeof/descriptor reclaim or ring head/tail.")
y += 8
ts("5. TX throughput: ifq enqueue vs NIC transmit", [
    t(f"rate(openbsd_net_ifq_tx_bytes_total{{{IQ}}}[{R}]) * 8", "ifq " + QL),
    t(f"rate(openbsd_net_nic_txq_bytes_total{{{IQ}}}[{R}]) * 8", "nic " + QL)], unit="bps", x=0,
   desc="ifq = bytes/s accepted by ifq_enqueue(). nic = bytes/s the MAC transmitted from that hardware queue (QBTC). Healthy: the two track each other. ifq > nic sustained: packets are accumulating in the ifq or on the TX ring, or the start routine is discarding them. Both flat with qdrops rising: the start routine is not dequeuing, so the ifq stays at maxqlen and every new enqueue is rejected.")
ts("5b. ifq enqueue minus NIC transmit (pps)", [
    t(f"rate(openbsd_net_ifq_tx_packets_total{{{IQ}}}[{R}]) - on(interface,queue) rate(openbsd_net_nic_txq_packets_total{{{IQ}}}[{R}])", QL)],
   unit="pps", x=12, min0=False,
   desc="Normally near zero. Positive: packets entering the ifq faster than the MAC sends them (accumulating in the ifq or on the TX ring, or discarded by the start routine). Shows which side stops first when a queue wedges.")
y += 8
ts("6. TX queue drops/s", [t(f"rate(openbsd_net_ifq_tx_qdrops_total{{{IQ}}}[{R}])", QL)], unit="pps", x=0,
   thresholds=[{"color": "green", "value": None}, {"color": "red", "value": 0.001}])
ts("7. Cumulative TX queue drops", [t(f"openbsd_net_ifq_tx_qdrops_total{{{IQ}}}", QL)], unit="none", x=12,
   desc="Raw kernel counter since boot (or since the queue was created).")
y += 8
state("8. Output-active (oactive) by queue", [t(f"openbsd_net_ifq_tx_oactive{{{IQ}}}", QL)], BOOL, w=12, x=0,
      desc="ifq_set_oactive(): the start routine ran out of free TX descriptors and stopped dequeuing; txeof clears it with ifq_clr_oactive(). In the ix0 wedges oactive stays 0 while qlen = maxqlen: the ifq is full, but the start routine is not blocked on the ring.")
ts("9. oactive transitions/s", [t(f"rate(openbsd_net_ifq_tx_oactives_total{{{IQ}}}[{R}])", QL)], unit="ops", x=12)
y += 8

# --- Interrupts & CPU ------------------------------------------------------------
row("Interrupts and CPU")
ts("10. MSI-X interrupts/s by queue", [
    t(f'rate(openbsd_net_intr_total{{{IF},queue=~"$queue"}}[{R}])', "{{source}} (irq{{irq}})"),
    t(f'rate(openbsd_net_intr_total{{{IF},queue=""}}[{R}])', "{{source}} link (irq{{irq}})")],
   unit="ops", x=0, desc="kern.intrcnt. A queue vector serves both RX and TX completion, so continued interrupts do not prove TX completion is running.")
ts("13a. Per-core CPU busy", [
    t(f'1 - rate(openbsd_net_cpu_seconds_total{{{I},mode="idle"}}[{R}])', "cpu{{cpu}} busy"),
    t(f'rate(openbsd_net_cpu_seconds_total{{{I},mode="interrupt"}}[{R}])', "cpu{{cpu}} interrupt")],
   unit="percentunit", x=12)
y += 8
ts("13b. System CPU by mode (all cores)", [
    t(f"avg by (mode) (rate(openbsd_net_cpu_seconds_total{{{I}}}[{R}]))", "{{mode}}")],
   unit="percentunit", x=0, stack=True)
ts("Load average", [t(f"openbsd_net_system_load_average{{{I}}}", "{{period}}")], unit="none", x=12)
y += 8

# --- RX queues -------------------------------------------------------------------
row("Receive queues")
ts("11. RX packets/s: NIC receive vs ifiq input", [
    t(f"rate(openbsd_net_ifq_rx_packets_total{{{IQ}}}[{R}])", "ifiq " + QL),
    t(f"rate(openbsd_net_nic_rxq_packets_total{{{IQ}}}[{R}])", "nic " + QL)], unit="pps", x=0,
   desc="nic = the MAC's per-queue receive counter QPRC (kstat ix-rxq). ifiq = packets rxeof passed to ifiq_input() (kstat rxq). nic > ifiq: frames received but not passed up (for example, the RX ring ran out of mbufs; see NIC qdrops). Also shows whether RX keeps flowing on a queue whose TX side has stalled.")
ts("12. RX drops and occupancy", [
    t(f"rate(openbsd_net_ifq_rx_qdrops_total{{{IQ}}}[{R}])", "ifiq qdrops/s " + QL),
    t(f"rate(openbsd_net_ifq_rx_fdrops_total{{{IQ}}}[{R}])", "ifiq fdrops/s " + QL),
    t(f"rate(openbsd_net_nic_rxq_qdrops_total{{{IQ}}}[{R}])", "nic qdrops/s (QPRDC) " + QL),
    t(f"openbsd_net_ifq_rx_qlen{{{IQ}}}", "ifiq qlen " + QL)], unit="short", x=12)
y += 8

# --- Interface & Ethernet ------------------------------------------------------------
row("Interfaces and Ethernet")
ts("14a. Interface throughput", [
    t(f"rate(openbsd_net_iface_rx_bytes_total{{{IF}}}[{R}]) * 8", "{{interface}} rx"),
    t(f"-rate(openbsd_net_iface_tx_bytes_total{{{IF}}}[{R}]) * 8", "{{interface}} tx")], unit="bps", x=0, min0=False)
ts("14b. Interface packets/s, errors, drops", [
    t(f"rate(openbsd_net_iface_rx_packets_total{{{IF}}}[{R}])", "{{interface}} rx pps"),
    t(f"rate(openbsd_net_iface_tx_packets_total{{{IF}}}[{R}])", "{{interface}} tx pps"),
    t(f"rate(openbsd_net_iface_tx_drops_total{{{IF}}}[{R}])", "{{interface}} tx drops/s"),
    t(f"rate(openbsd_net_iface_rx_drops_total{{{IF}}}[{R}])", "{{interface}} rx drops/s"),
    t(f"rate(openbsd_net_iface_rx_errors_total{{{IF}}}[{R}]) + rate(openbsd_net_iface_tx_errors_total{{{IF}}}[{R}])", "{{interface}} errors/s")],
   unit="pps", x=12)
y += 8
ts("15. Ethernet CRC errors/s", [
    t(f'rate(openbsd_net_nic_hw_stat_total{{{IF},stat=~".*crc.*"}}[{R}])', "{{interface}} {{stat}}")], unit="pps", x=0,
   thresholds=[{"color": "green", "value": None}, {"color": "red", "value": 0.001}])
ts("16. Ethernet XON/XOFF (PAUSE) frames/s", [
    t(f'rate(openbsd_net_nic_hw_stat_total{{{IF},stat=~".*x(on|off).*"}}[{R}])', "{{interface}} {{stat}}")], unit="pps", x=12)
y += 8
state("17a. Link up / running", [
    t(f"1 - openbsd_net_iface_link_up{{{IF}}}", "{{interface}} link down"),
    t(f"openbsd_net_iface_admin_up{{{IF}}} - openbsd_net_iface_running{{{IF}}}", "{{interface}} up but not running")],
    BOOL, w=8, x=0)
ts("17b. Negotiated speed", [t(f"openbsd_net_iface_speed_bits_per_second{{{IF}}}", "{{interface}}")], unit="bps", w=8, x=8)
ts("17c. Link/reset transitions and log events", [
    t(f"increase(openbsd_net_iface_link_transitions_total{{{IF}}}[{R}])", "{{interface}} link transitions"),
    t(f"increase(openbsd_net_iface_running_transitions_total{{{IF}}}[{R}])", "{{interface}} running transitions"),
    t(f"sum by (category, interface) (increase(openbsd_net_log_events_total{{{I}}}[{R}]))", "log {{category}} {{interface}}")],
   unit="none", w=8, x=16, draw="bars",
   desc="Routing-socket RTM_IFINFO transitions plus kernel syslog lines in categories watchdog/reset/driver_error (events the kernel does not count).")
y += 8
state("Flow control and offload", [
    t(f"openbsd_net_iface_flowcontrol_rx_pause{{{IF}}}", "{{interface}} rxpause"),
    t(f"openbsd_net_iface_flowcontrol_tx_pause{{{IF}}}", "{{interface}} txpause"),
    t(f"openbsd_net_iface_lro_enabled{{{IF}}}", "{{interface}} LRO"),
    t(f"openbsd_net_iface_media_full_duplex{{{IF}}}", "{{interface}} full-duplex")],
    [{"type": "value", "options": {"0": {"text": "off", "color": "text"}, "1": {"text": "on", "color": "blue"}}}],
    w=12, x=0)
ts("Hardware packet size distribution", [
    t(f'rate(openbsd_net_nic_hw_stat_total{{{IF},stat=~"(rx|tx)_[0-9].*b"}}[{R}])', "{{interface}} {{stat}}")],
   unit="pps", x=12, stack=True)
y += 8

# --- Memory -----------------------------------------------------------------------
row("Network memory (mbufs)")
ts("18a. Network memory", [
    t(f"openbsd_net_mbuf_network_memory_bytes{{{I}}}", "{{kind}}")], unit="bytes", w=8, x=0)
ts("18b. Cluster pools in use", [
    t(f"openbsd_net_mbuf_pool_in_use{{{I}}}", "{{pool}} ({{size}}B)"),
    t(f"openbsd_net_mbufs_in_use{{{I}}}", "mbufs")], unit="none", w=8, x=8)
ts("19. Mbuf allocation failures / delays /s", [
    t(f"rate(openbsd_net_mbuf_drops_total{{{I}}}[{R}])", "denied"),
    t(f"rate(openbsd_net_mbuf_wait_total{{{I}}}[{R}])", "delayed"),
    t(f"rate(openbsd_net_mbuf_drain_total{{{I}}}[{R}])", "drain calls"),
    t(f"sum by (pool) (rate(openbsd_net_mbuf_pool_alloc_failures_total{{{I}}}[{R}]))", "pool fail {{pool}}")],
   unit="ops", w=8, x=16, thresholds=[{"color": "green", "value": None}, {"color": "red", "value": 0.001}])
y += 8

# --- PF ---------------------------------------------------------------------------
row("PF")
ts("20a. PF state table utilization", [
    t(f'pf_state_total{{{I}}} / on(instance) openbsd_net_pf_limit{{{I},limit="states"}}', "states / limit")],
   unit="percentunit", w=8, x=0,
   thresholds=[{"color": "green", "value": None}, {"color": "yellow", "value": 0.7}, {"color": "red", "value": 0.9}],
   desc="pf_state_total comes from pf_exporter; the limit from this exporter (pfctl -sm).")
ts("20b. PF congestion, memory, state failures /s", [
    t(f'rate(openbsd_net_pf_reason_total{{{I},reason=~"congestion|memory|state-insert|state-limit|src-limit"}}[{R}])', "{{reason}}")],
   unit="pps", w=8, x=8, thresholds=[{"color": "green", "value": None}, {"color": "red", "value": 0.001}])
ts("20c. PF state ops/s", [
    t(f"rate(pf_state_inserts_total{{{I}}}[{R}])", "inserts"),
    t(f"rate(pf_state_removals_total{{{I}}}[{R}])", "removals"),
    t(f"rate(pf_state_searches_total{{{I}}}[{R}])", "searches")], unit="ops", w=8, x=16)
y += 8

# --- Exporter ---------------------------------------------------------------------
row("Exporter health")
state("Collector status", [t(f"1 - openbsd_net_exporter_collector_up{{{I}}}", "{{collector}}")],
      [{"type": "value", "options": {"0": {"text": "ok", "color": "green"}, "1": {"text": "FAIL", "color": "red"}}}],
      w=12, x=0)
ts("Collector duration", [t(f"openbsd_net_exporter_collector_duration_seconds{{{I}}}", "{{collector}}")], unit="s", x=12)
y += 8


def var(name, query, multi=True, include_all=True, label=None):
    return {"name": name, "label": label or name, "type": "query", "datasource": DS,
            "query": {"query": query, "refId": "v"}, "definition": query, "refresh": 2,
            "multi": multi, "includeAll": include_all, "allValue": ".*", "sort": 3,
            "current": {"selected": True, "text": ["All"], "value": ["$__all"]} if include_all else {}}


dash = {
    "uid": "openbsd-fw-perf",
    "title": "OpenBSD Firewall Performance",
    "tags": ["openbsd", "firewall", "network"],
    "editable": True,
    "graphTooltip": 1,
    "refresh": "30s",
    "time": {"from": "now-6h", "to": "now"},
    "schemaVersion": 39,
    "annotations": {"list": [
        {"name": "TX stall onset", "datasource": DS, "enable": True, "iconColor": "red",
         "expr": f"changes(openbsd_net_txq_stall_incidents_total{{{I}}}[1m]) > 0",
         "titleFormat": "TX stall {{interface}} q{{queue}}", "step": "5s"},
        # Grafana renders a missing {{label}} as the label's name, so every label a
        # titleFormat references must be present on every series the query returns.
        {"name": "Link change", "datasource": DS, "enable": True, "iconColor": "orange",
         "expr": f"sum by (interface) (changes(openbsd_net_iface_link_transitions_total{{{I}}}[1m])) > 0",
         "titleFormat": "{{interface}} link state change", "step": "5s"},
        {"name": "Interface down/up", "datasource": DS, "enable": True, "iconColor": "yellow",
         "expr": f"sum by (interface) (changes(openbsd_net_iface_running_transitions_total{{{I}}}[1m])) > 0",
         "titleFormat": "{{interface}} interface down/up", "step": "5s"},
        {"name": "Kernel log event", "datasource": DS, "enable": True, "iconColor": "dark-orange",
         "expr": f'label_replace(sum by (category, interface) (increase(openbsd_net_log_events_total{{{I}}}[1m])) > 0, "interface", "no device", "interface", "")',
         "titleFormat": "kernel log: {{category}} ({{interface}})", "step": "5s"},
        {"name": "Reboot", "datasource": DS, "enable": True, "iconColor": "purple",
         "expr": f"changes(openbsd_net_system_boot_time_seconds{{{I}}}[1m]) > 0", "titleFormat": "boot", "step": "15s"},
    ]},
    "templating": {"list": [
        var("instance", "label_values(openbsd_net_exporter_up, instance)", multi=False, include_all=False),
        var("interface", 'label_values(openbsd_net_ifq_tx_qlen{instance=~"$instance"}, interface)'),
        var("queue", 'label_values(openbsd_net_ifq_tx_qlen{instance=~"$instance",interface=~"$interface"}, queue)'),
    ]},
    "panels": panels,
}
dash["templating"]["list"][0]["current"] = {"selected": True, "text": "bermuda", "value": "bermuda"}

js = json.dumps(dash, indent=2)
if len(sys.argv) > 1 and sys.argv[1] == "--cr":
    body = "\n".join("    " + l for l in js.splitlines())
    print(f"""apiVersion: grafana.integreatly.org/v1beta1
kind: GrafanaDashboard
metadata:
  name: openbsd-firewall-performance
  namespace: grafana
spec:
  instanceSelector:
    matchLabels:
      dashboards: "grafana"
  folderRef: infrastructure
  resyncPeriod: 5m
  json: |
{body}""")
else:
    print(js)
