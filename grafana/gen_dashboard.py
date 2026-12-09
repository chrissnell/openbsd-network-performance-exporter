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


def ts(title, targets, unit="short", w=12, x=0, h=8, stack=False, min0=True,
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
    p = {"type": "timeseries", "title": title, "id": nid(), "datasource": DS, "description": DESC[title],
         "gridPos": place(w, h, x), "interval": "5s",
         "fieldConfig": {"defaults": d, "overrides": overrides or []},
         "options": {"legend": {"displayMode": "table", "placement": "right", "calcs": ["lastNotNull", "max"]},
                     "tooltip": {"mode": "multi", "sort": "desc"}},
         "targets": [dict(t, refId=chr(65 + i), datasource=DS) for i, t in enumerate(targets)]}
    panels.append(p)
    return p


def state(title, targets, mappings, w=12, x=0, h=8):
    panels.append({"type": "state-timeline", "title": title, "id": nid(), "datasource": DS,
                   "description": DESC[title], "gridPos": place(w, h, x), "interval": "5s",
                   "fieldConfig": {"defaults": {"mappings": mappings, "color": {"mode": "thresholds"},
                                                "thresholds": {"mode": "absolute", "steps": [
                                                    {"color": "green", "value": None},
                                                    {"color": "red", "value": 1}]}},
                                   "overrides": []},
                   "options": {"showValue": "never", "mergeValues": True, "rowHeight": 0.8,
                               "legend": {"showLegend": False}},
                   "targets": [dict(t, refId=chr(65 + i), datasource=DS) for i, t in enumerate(targets)]})


def stat(title, expr, w=6, x=0, h=4, unit="short", steps=None, mappings=None, legend=""):
    panels.append({"type": "stat", "title": title, "id": nid(), "datasource": DS, "description": DESC[title],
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

# Panel descriptions (Markdown, shown in the panel's info tooltip), keyed by title.
# Every panel must have one: the helpers look them up and fail on a missing title.
DESC = {
    "Queues stalled now":
        "How many TX queues the exporter considers stuck right now. A queue counts as stuck when its waiting "
        "line (ifq) is full, nothing has left it, the card has sent nothing from that queue, and drops are "
        "rising, all continuously for 45 seconds.\n\n**Healthy:** 0. **Problem:** anything above 0. A diagnostic "
        "bundle is written to `/var/db/network_performance_exporter` on the firewall at the start of each stall.",
    "Stall incidents (range)":
        "How many separate stalls started in the selected time range, across all queues. An outage on one "
        "interface usually stalls all of its queues at once, so one ix0 outage counts as 4.",
    "Uptime":
        "Time since the firewall last booted. A drop to near zero means it rebooted.",
    "Kernel":
        "Build number and date of the running kernel (kern.version). Use it to tell whether a problem comes "
        "back after an upgrade.",
    "21a. Stall state by queue":
        "One row per TX queue (ifq), named interface and queue number, for example `ix0 q2`. Red while the "
        "exporter considers that queue stalled (same rules as *Queues stalled now*).\n\nOn ix, queue N is also "
        "the card's TX ring N and interrupt vector `ix0:N`.",
    "21b. Stall duration / pre-stall condition time":
        "Two lines per queue.\n\n**conditions holding:** how long a queue has looked stuck, before it has done "
        "so for the full 45 seconds needed to call it a stall. Short rises that fall back to 0 are normal "
        "during traffic bursts.\n\n**stalled:** how long a confirmed stall has lasted, counted from the last "
        "moment the queue made progress.\n\n**Healthy:** both at 0.",
    "1. TX ifq length (qlen)":
        "How many packets are waiting in each TX queue's waiting line (ifq) right now. The dashed red line is "
        "the most the line can hold (maxqlen; 255 on ix).\n\n**Healthy:** near 0, with short spikes during "
        "bursts. **Problem:** a queue pinned on the red line. The line is full, so new packets are dropped "
        "(panel 6).",
    "2. TX queue utilization (qlen / maxqlen)":
        "Panel 1 as a percentage of each line's capacity. Yellow above 50%, red above 95%.\n\n"
        "**Problem:** staying red means the queue is full and dropping.",
    "3. ifq TX enqueues/s":
        "Packets per second accepted into each TX queue's waiting line (ifq). This counts packets the kernel "
        "wants to send at the moment they join the line, not when they leave the box. Packets turned away "
        "because the line was full are not counted here; they appear as drops in panel 6.\n\n"
        "Source: kstat `<if>:0:txq:<q>`.",
    "4. Packets sent on the wire per TX queue (NIC QPTC counter)":
        "Packets per second the network card actually transmitted from each TX queue: what really left the "
        "box on the cable. It comes from the card's own per-queue counter (QPTC), which ix copies into kstat "
        "`<if>:0:ix-txq:<q>` once a second, so it moves in 1-second steps.\n\n**Healthy:** follows panel 3. "
        "**Problem:** 0 while panel 3 or panel 6 shows traffic trying to go out.\n\nOnly drivers that publish "
        "per-queue hardware counters (ix) appear here.",
    "5. TX throughput: ifq enqueue vs NIC transmit":
        "Bits per second per queue at both ends: **ifq** = entering the waiting line, **nic** = leaving the "
        "card.\n\n**Healthy:** the two lines overlap.\n\n**ifq above nic for a while:** packets are piling up "
        "between the line and the cable.\n\n**Both at 0 while drops rise (panel 6):** nothing is being taken "
        "out of the line, so it stays full and every new packet is dropped. This was the 9 December 2026 ix0 "
        "outage.",
    "5b. ifq enqueue minus NIC transmit (pps)":
        "Panel 3 minus panel 4, in packets per second.\n\n**Healthy:** close to 0, with some wobble because the "
        "card's counter updates once a second. **Positive and staying positive:** packets go into the line "
        "faster than the card sends them. When a queue wedges, this shows which side stopped first.",
    "6. TX queue drops/s":
        "Packets per second thrown away because a TX queue's waiting line was full (qdrops). The red line "
        "marks any rate above zero.\n\n**Healthy:** 0, or brief blips during bursts. **Problem:** a steady rate "
        "means a queue is full and not draining.",
    "7. Cumulative TX queue drops":
        "Total TX queue drops since boot, or since the interface's queues were recreated. Steps show when "
        "drops happened; a flat line means none.",
    "8. Output-active (oactive) by queue":
        "Whether the driver has paused taking packets from each queue because the card's TX ring has no free "
        "slots (the oactive flag). It turns off again once the card finishes sending and slots free up.\n\n"
        "**Healthy:** off, with brief on periods under heavy load. That is normal backpressure.\n\nIn the ix0 "
        "outages it stays **off** while the queue is full: the driver isn't waiting for ring space, it simply "
        "isn't taking packets.",
    "9. oactive transitions/s":
        "How often per second the oactive flag turned on (ring full, driver paused). Occasional nonzero values "
        "under load are normal backpressure. 0 during an outage with a full queue means the driver never "
        "reached a full ring.",
    "10. MSI-X interrupts/s by queue":
        "Interrupts per second for each of the network card's interrupt vectors (same data as `vmstat -i`).\n\n"
        "A queue vector such as `ix0:2` fires for both finished sends and received packets on that queue, so "
        "interrupts continuing does not prove sending works.\n\nThe **link** vector (no queue number) fires on "
        "link changes. Spikes there mean the cable link went down or came up.",
    "13a. Per-core CPU busy":
        "Per CPU core: **busy** = share of time not idle; **interrupt** = share spent handling hardware "
        "interrupts, where most packet work shows up.\n\nOne core near 100% can bottleneck a queue even when "
        "the system overall looks idle.",
    "13b. System CPU by mode (all cores)":
        "Average across all cores, stacked by what the CPU was doing: **user** (programs), **system** "
        "(kernel), **interrupt** (hardware interrupts), **spin** (waiting on kernel locks), **nice**, "
        "**idle**.\n\nHigh spin means cores are competing for kernel locks.",
    "Load average":
        "Unix load average over 1, 5 and 15 minutes: roughly, how many processes were running or waiting to "
        "run. Packet forwarding happens mostly inside the kernel, so this is a weak signal for network "
        "problems. It is more useful for spotting something else on the box using CPU.",
    "11. RX packets/s: NIC receive vs ifiq input":
        "Packets per second received on each queue, at two points: **nic** = frames the card received on that "
        "queue (its QPRC counter); **ifiq** = packets the driver then passed into the kernel's input queue.\n\n"
        "**Healthy:** the lines overlap. **nic above ifiq:** the card received frames that didn't make it into "
        "the kernel; check the drops in panel 12.\n\nAlso shows whether receiving still works on a queue whose "
        "sending has stalled.",
    "12. RX drops and occupancy":
        "Receive-side drops per second, and the input queue's current length.\n\n**ifiq qdrops:** dropped "
        "because the kernel's input queue for that ring was already too long (the kernel is falling behind).\n\n"
        "**ifiq fdrops:** discarded on purpose by a BPF filter (a packet-capture program can ask for this); "
        "usually 0.\n\n**nic qdrops:** frames the card dropped because that queue's RX ring had no free "
        "buffers.\n\n**ifiq qlen:** packets waiting in the input queue now.\n\n**Healthy:** all drops 0, qlen "
        "near 0.",
    "14a. Interface throughput":
        "Bits per second per interface: received above the zero line, transmitted below it (drawn negative so "
        "both fit on one chart). Whole-interface totals kept by the kernel, across all queues.",
    "14b. Interface packets/s, errors, drops":
        "Per interface: packets per second in each direction, plus drops and errors per second. These are the "
        "whole-interface totals that `netstat -i` shows.\n\n**Healthy:** errors and drops at 0.",
    "15. Ethernet CRC errors/s":
        "Frames per second that arrived damaged (failed the Ethernet checksum). Usually caused by a bad "
        "cable, connector or port, or a noisy link. The red line marks any rate above zero.\n\n**Healthy:** 0.",
    "16. Ethernet XON/XOFF (PAUSE) frames/s":
        "Ethernet pause frames per second: one end of the link asking the other to stop sending briefly "
        "(XOFF) or to resume (XON) because its buffers are filling.\n\n**tx** = this firewall asking the other "
        "side to pause; **rx** = the other side asking the firewall to pause.\n\nOccasional bursts are normal; "
        "a steady stream means one side can't keep up.",
    "17a. Link up / running":
        "Two rows per interface.\n\n**link down:** red while there is no working link on the cable (no "
        "carrier).\n\n**up but not running:** red when the interface is configured up but the driver hasn't "
        "marked it running (starting up, or stuck).\n\n**Healthy:** all green. A green link does not prove "
        "traffic flows: during the 9 December 2026 ix0 outage the link showed up while nothing passed.",
    "17b. Negotiated speed":
        "The link speed the card agreed with the device at the other end. A drop (10G to 1G, or to 0) means "
        "the link renegotiated or went down.",
    "17c. Link/reset transitions and log events":
        "Events per interval, as bars.\n\n**link transitions:** the link went down or came up.\n\n**running "
        "transitions:** the interface was taken down and up, for example with `ifconfig`.\n\n**log:** kernel "
        "messages matched as watchdog, reset or driver_error. These are the only record of such events, "
        "because the kernel doesn't count them.\n\nCounts start at 0 whenever the exporter restarts.",
    "Flow control and offload":
        "On/off settings per interface.\n\n**rxpause / txpause:** whether Ethernet flow control (pause frames, "
        "panel 16) was agreed for each direction.\n\n**LRO:** large receive offload, where the card merges "
        "incoming TCP segments into bigger packets.\n\n**full-duplex:** whether the link sends and receives at "
        "the same time.\n\nThese rarely change; a change usually follows a link renegotiation.",
    "Hardware packet size distribution":
        "Packets per second by size range (64 bytes, 65 to 127, and so on up to the maximum), counted by the "
        "card and stacked. Small packets cost much more work per byte than large ones, so a shift toward small "
        "sizes can explain high CPU or interrupt load at modest bandwidth.",
    "18a. Network memory":
        "Kernel memory used for network buffers: **current**, **peak** since boot, and **max** (the configured "
        "limit). Same figures as `netstat -m`.\n\n**Problem:** current approaching max. Allocations then start "
        "failing (panel 19) and packets are dropped.",
    "18b. Cluster pools in use":
        "Network buffers in use, per pool. **mbufs** are small buffers that hold packet headers; the cluster "
        "pools (`mcl2k`, `mcl9k` and so on) hold packet data of each size.\n\nSteady growth that never comes "
        "back down can mean buffers are leaking.",
    "19. Mbuf allocation failures / delays /s":
        "Per second: **denied** = buffer allocations that failed; **delayed** = allocations that had to wait; "
        "**drain calls** = times the kernel asked its subsystems to give buffers back under memory pressure; "
        "**pool fail** = failed allocations per pool. The red line marks any rate above zero.\n\n**Healthy:** "
        "all 0. Failures mean packets are being dropped for lack of memory.",
    "20a. PF state table utilization":
        "How full pf's state table is: current states divided by the configured limit (`pfctl -sm`). Each "
        "tracked connection uses one state. Yellow at 70%, red at 90%.\n\nWhen the table is full, new "
        "connections are refused (state-limit in panel 20b). The state count comes from pf_exporter; the limit "
        "comes from this exporter.",
    "20b. PF congestion, memory, state failures /s":
        "Packets per second that pf dropped or could not track, by reason.\n\n**congestion:** the network "
        "stack reported a full queue. **memory:** pf could not allocate memory. **state-insert:** a new state "
        "clashed with an existing one. **state-limit:** the state table was full. **src-limit:** a "
        "per-source limit in the ruleset was reached.\n\nThe red line marks any rate above zero. "
        "**Healthy:** all 0.",
    "20c. PF state ops/s":
        "Per second: states created (**inserts**), states removed (**removals**), and state table lookups "
        "(**searches**, roughly one per packet). Inserts and removals roughly match in steady state; a gap "
        "means the table is growing or shrinking.",
    "Collector status":
        "One row per collector inside the exporter (queues, interrupts, interfaces, pf, memory, log watcher "
        "and so on). Red (FAIL) when that collector's last run failed. Its metrics are missing until it "
        "recovers; the other collectors keep working.",
    "Collector duration":
        "How long each collector's last run took. The fast collectors run every 5 seconds, so durations "
        "approaching that would delay samples. A sudden increase means the kernel calls that collector makes "
        "have become slow.",
}

# --- Stall detection -------------------------------------------------------
row("TX queue stall detection")
stat("Queues stalled now", f"sum(openbsd_net_txq_stall_active{{{I}}}) or vector(0)", w=4, x=0,
     steps=[{"color": "green", "value": None}, {"color": "red", "value": 1}])
stat("Stall incidents (range)", f"sum(increase(openbsd_net_txq_stall_incidents_total{{{I}}}[$__range]))", w=4, x=4,
     steps=[{"color": "green", "value": None}, {"color": "orange", "value": 1}])
stat("Uptime", f"openbsd_net_system_uptime_seconds{{{I}}}", w=4, x=8, unit="s")
stat("Kernel", f"openbsd_net_system_kernel_info{{{I}}}", w=12, x=12, legend="#{{build}} {{build_date}}",
     mappings=[{"type": "value", "options": {"1": {"text": " "}}}])
y += 4
state("21a. Stall state by queue", [t(f"openbsd_net_txq_stall_active{{{IQ}}}", QL)], BOOL, w=12, x=0)
ts("21b. Stall duration / pre-stall condition time", [
    t(f"openbsd_net_txq_stall_duration_seconds{{{IQ}}}", "stalled " + QL),
    t(f"openbsd_net_txq_stall_candidate_seconds{{{IQ}}}", "conditions holding " + QL)], unit="s", x=12)
y += 8

# --- TX queues -----------------------------------------------------------------
row("Transmit: ifq enqueue vs NIC transmit")
ts("1. TX ifq length (qlen)", [
    t(f"openbsd_net_ifq_tx_qlen{{{IQ}}}", QL),
    t(f"max by (interface) (openbsd_net_ifq_tx_maxqlen{{{IF}}})", "{{interface}} maxqlen")],
   unit="none", x=0,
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
   unit="pps", x=0)
ts("4. Packets sent on the wire per TX queue (NIC QPTC counter)", [t(f"rate(openbsd_net_nic_txq_packets_total{{{IQ}}}[{R}])", QL)],
   unit="pps", x=12)
y += 8
ts("5. TX throughput: ifq enqueue vs NIC transmit", [
    t(f"rate(openbsd_net_ifq_tx_bytes_total{{{IQ}}}[{R}]) * 8", "ifq " + QL),
    t(f"rate(openbsd_net_nic_txq_bytes_total{{{IQ}}}[{R}]) * 8", "nic " + QL)], unit="bps", x=0)
ts("5b. ifq enqueue minus NIC transmit (pps)", [
    t(f"rate(openbsd_net_ifq_tx_packets_total{{{IQ}}}[{R}]) - on(interface,queue) rate(openbsd_net_nic_txq_packets_total{{{IQ}}}[{R}])", QL)],
   unit="pps", x=12, min0=False)
y += 8
ts("6. TX queue drops/s", [t(f"rate(openbsd_net_ifq_tx_qdrops_total{{{IQ}}}[{R}])", QL)], unit="pps", x=0,
   thresholds=[{"color": "green", "value": None}, {"color": "red", "value": 0.001}])
ts("7. Cumulative TX queue drops", [t(f"openbsd_net_ifq_tx_qdrops_total{{{IQ}}}", QL)], unit="none", x=12)
y += 8
state("8. Output-active (oactive) by queue", [t(f"openbsd_net_ifq_tx_oactive{{{IQ}}}", QL)], BOOL, w=12, x=0)
ts("9. oactive transitions/s", [t(f"rate(openbsd_net_ifq_tx_oactives_total{{{IQ}}}[{R}])", QL)], unit="ops", x=12)
y += 8

# --- Interrupts & CPU ------------------------------------------------------------
row("Interrupts and CPU")
ts("10. MSI-X interrupts/s by queue", [
    t(f'rate(openbsd_net_intr_total{{{IF},queue=~"$queue"}}[{R}])', "{{source}} (irq{{irq}})"),
    t(f'rate(openbsd_net_intr_total{{{IF},queue=""}}[{R}])', "{{source}} link (irq{{irq}})")],
   unit="ops", x=0)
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
    t(f"rate(openbsd_net_nic_rxq_packets_total{{{IQ}}}[{R}])", "nic " + QL)], unit="pps", x=0)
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
    t(f'label_replace(sum by (category, interface) (increase(openbsd_net_log_events_total{{{I}}}[{R}])), "interface", "no device", "interface", "")', "log {{category}} ({{interface}})")],
   unit="none", w=8, x=16, draw="bars")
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
   thresholds=[{"color": "green", "value": None}, {"color": "yellow", "value": 0.7}, {"color": "red", "value": 0.9}])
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
