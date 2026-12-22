#!/usr/bin/env python3
"""Loopback UDP proxy with network faults, for the X Air connection checks.

Read one JSON object per line on stdin and answer "ok". Keys that are missing keep
their value: drop, duplicate (0 to 1), delay, jitter (seconds; jitter reorders),
silent (true or false), target ("host:port"), model, firmware (text in identity replies),
watch (address prefix). {"seen": true} answers with the packets sent to the mixer under
the watched prefix, as [address, first argument], and forgets them.
"""
import argparse
import asyncio
import ipaddress
import json
import random
import sys


def endpoint(text):
    host, port = text.rsplit(':', 1)
    if not ipaddress.ip_address(host).is_loopback:
        raise ValueError('Loopback addresses only')
    return host, int(port)


def padded(text):
    raw = text.encode() + b'\0'
    return raw + b'\0' * (-len(raw) % 4)


def rename(data, model, firmware):
    """Replace the model and firmware in an /info or /xinfo reply."""
    address = data.split(b'\0', 1)[0]
    if address not in (b'/info', b'/xinfo'):
        return data
    at, texts = 0, []
    while at < len(data):
        end = data.index(b'\0', at)
        texts.append(data[at:end].decode())
        at = (end // 4 + 1) * 4
    if len(texts) != 6 or texts[1] != ',ssss':
        return data
    texts[4] = texts[4] if model is None else model
    texts[5] = texts[5] if firmware is None else firmware
    return b''.join(map(padded, texts))


def message(data):
    """Address and first argument of a packet. Enough for single settings."""
    end = data.index(b'\0')
    at = (end // 4 + 1) * 4
    tags_end = data.find(b'\0', at)
    tags = data[at:tags_end].decode()
    at = (tags_end // 4 + 1) * 4
    value = None
    if tags.startswith(',s'):
        value = data[at:data.index(b'\0', at)].decode()
    elif tags.startswith(',i'):
        value = int.from_bytes(data[at:at + 4], 'big', signed=True)
    return [data[:end].decode(), value]


class Proxy:
    def __init__(self, target, seed):
        self.faults = {'drop': 0.0, 'duplicate': 0.0, 'delay': 0.0, 'jitter': 0.0, 'silent': False,
                       'target': target, 'model': None, 'firmware': None, 'watch': None}
        self.seen = []
        self.random = random.Random(seed)
        self.listener = None
        self.upstream = {}

    def carry(self, send, data):
        f = self.faults
        if f['silent'] or self.random.random() < f['drop']:
            return
        for _ in range(1 + (self.random.random() < f['duplicate'])):
            wait = f['delay'] + self.random.random() * f['jitter']
            if wait:
                asyncio.get_running_loop().call_later(wait, send, data)
            else:
                send(data)

    async def forward(self, data, client):
        watch = self.faults['watch']
        if watch is not None and data.startswith(watch.encode()):
            self.seen.append(message(data))
        if client not in self.upstream:
            # One socket per client: the mixer tells clients apart by port.
            ready = asyncio.get_running_loop().create_future()
            self.upstream[client] = ready
            transport, _ = await asyncio.get_running_loop().create_datagram_endpoint(
                lambda: Side(lambda reply, _: self.carry(
                    lambda d: self.listener.sendto(d, client),
                    rename(reply, self.faults['model'], self.faults['firmware']))),
                local_addr=('127.0.0.1', 0))
            ready.set_result(transport)
        transport = await asyncio.shield(self.upstream[client])
        self.carry(lambda d: transport.sendto(d, endpoint(self.faults['target'])), data)


class Side(asyncio.DatagramProtocol):
    def __init__(self, receive):
        self.receive = receive

    def datagram_received(self, data, addr):
        self.receive(data, addr)


async def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--listen', required=True)
    parser.add_argument('--target', required=True)
    parser.add_argument('--broadcast', help='Also answer discovery sent to this broadcast address')
    parser.add_argument('--seed', type=int, default=1)
    args = parser.parse_args()
    endpoint(args.target)
    loop = asyncio.get_running_loop()
    proxy = Proxy(args.target, args.seed)
    tasks = set()

    def receive(data, client):
        task = loop.create_task(proxy.forward(data, client))
        tasks.add(task)
        task.add_done_callback(tasks.discard)

    host, port = endpoint(args.listen)
    proxy.listener, _ = await loop.create_datagram_endpoint(lambda: Side(receive), local_addr=(host, port))
    if args.broadcast:
        await loop.create_datagram_endpoint(
            lambda: Side(receive), local_addr=(args.broadcast, port), allow_broadcast=True)
    print('ready', flush=True)
    while line := await loop.run_in_executor(None, sys.stdin.readline):
        change = json.loads(line)
        if change.pop('seen', False):
            print(json.dumps(proxy.seen), flush=True)
            proxy.seen = []
            continue
        if unknown := set(change) - set(proxy.faults):
            raise ValueError(f'Unknown settings: {sorted(unknown)}')
        if 'target' in change:
            endpoint(change['target'])
        proxy.faults.update(change)
        print('ok', flush=True)


if __name__ == '__main__':
    asyncio.run(main())
