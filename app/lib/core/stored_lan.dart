import 'package:flutter/foundation.dart';

/// Wired preferences are distinct from the current interface and endpoint.
abstract interface class StoredLanStore implements Listenable {
  String? get lanUnavailable;

  /// Whether this mixer has network settings to read at all.
  bool get lanOffered;
  Future<StoredLan> readStoredLan();
  bool lanIsCurrent(StoredLan snapshot);
  Future<LanOutcome> writeStoredLan(
    StoredLan snapshot,
    LanValues desired, {
    required bool apply,
  });
  void closeStoredLan();
}

class LanException implements Exception {
  final String message;
  const LanException(this.message);
}

enum LanOutcome { stored, applyUnconfirmed }

enum LanMode {
  manual('static', 'Static'),
  dhcp('dhcp', 'DHCP'),
  server('dhcp_server', 'DHCP server');

  final String id;
  final String label;
  const LanMode(this.id, this.label);
  static LanMode? parse(Object? id) =>
      values.where((mode) => mode.id == id).firstOrNull;
}

const _invalid = LanException(
  'The network settings could not be read. Read again.',
);

List<int>? _octets(String ip) {
  final parts = ip.split('.');
  if (parts.length != 4) return null;
  final bytes = <int>[];
  for (final part in parts) {
    final value = int.tryParse(part);
    if (value == null || value < 0 || value > 255 || '$value' != part) {
      return null;
    }
    bytes.add(value);
  }
  return bytes;
}

String _ip(Object? raw) {
  if (raw is! List ||
      raw.length != 4 ||
      raw.any((v) => v is! int || v < 0 || v > 255)) {
    throw _invalid;
  }
  return raw.join('.');
}

typedef LanValues = ({
  LanMode mode,
  String address,
  String mask,
  String gateway,
});

LanValues parseLanValues(Object? raw) {
  if (raw is! Map) throw _invalid;
  final mode = LanMode.parse(raw['mode']);
  if (mode == null) throw _invalid;
  return (
    mode: mode,
    address: _ip(raw['address']),
    mask: _ip(raw['mask']),
    gateway: _ip(raw['gateway']),
  );
}

extension LanValueChecks on LanValues {
  Map<String, dynamic> toWire() => {
    'mode': mode.id,
    'address': _octets(address) ?? (throw _invalid),
    'mask': _octets(mask) ?? (throw _invalid),
    'gateway': _octets(gateway) ?? (throw _invalid),
  };

  String? validate(LanValues previous) {
    if (mode == LanMode.dhcp &&
        address == previous.address &&
        mask == previous.mask &&
        gateway == previous.gateway) {
      return null;
    }
    int? asInt(String value) =>
        _octets(value)?.fold<int>(0, (n, byte) => n * 256 + byte);
    final ip = asInt(address);
    final subnet = asInt(mask);
    final router = asInt(gateway);
    if (ip == null) return 'Enter an address like 192.168.1.20.';
    if (subnet == null) return 'Enter a mask like 255.255.255.0.';
    final hosts = 0xffffffff - subnet;
    if (subnet == 0 || hosts < 3 || hosts & (hosts + 1) != 0) {
      return 'This subnet mask is not valid. Example: 255.255.255.0.';
    }
    bool usable(int value) {
      final first = value ~/ 0x1000000;
      final host = value & hosts;
      return first >= 1 &&
          first < 224 &&
          first != 127 &&
          host != 0 &&
          host != hosts;
    }

    if (!usable(ip)) return 'This address does not fit the subnet mask.';
    if (router == null ||
        (router != 0 &&
            (!usable(router) ||
                router & subnet != ip & subnet ||
                (mode != LanMode.server && router == ip)))) {
      return 'The gateway does not fit the address. Use 0.0.0.0 for none.';
    }
    return null;
  }
}

class StoredLan {
  final int generation;
  final String _interface;
  final String? endpoint;
  final LanValues stored;
  final List<LanMode> modes;
  final bool canApply;
  const StoredLan._(
    this.generation,
    this._interface,
    this.endpoint,
    this.stored,
    this.modes,
    this.canApply,
  );

  String get activeInterface => switch (_interface) {
    'ethernet' => 'Ethernet',
    'wireless_client' => 'Wi-Fi',
    'access_point' => 'Access point',
    _ => throw _invalid,
  };

  bool get editable => modes.contains(stored.mode);

  factory StoredLan.parse(Map<String, dynamic> result, String peer) {
    final snapshot = result['snapshot'];
    if (snapshot is! Map) throw _invalid;
    final generation = snapshot['generation'];
    final active = snapshot['active_mode'];
    if (generation is! int ||
        generation < 0 ||
        active is! String ||
        !const [
          'ethernet',
          'wireless_client',
          'access_point',
        ].contains(active)) {
      throw _invalid;
    }
    final stored = parseLanValues(snapshot['stored']);
    // Older or unrecognized capability responses are view-only.
    final caps = result['capabilities'];
    final raw = caps is Map ? caps['guarded_modes'] : null;
    final modes = raw is List
        ? raw.map(LanMode.parse).whereType<LanMode>().toSet()
        : <LanMode>{};
    final recognized = raw is List && modes.length == raw.length;
    final host = peer.replaceFirst(RegExp(r':\d+$'), '');
    return StoredLan._(
      generation,
      active,
      _octets(host) != null ? host : null,
      stored,
      recognized ? List.unmodifiable(modes) : const [],
      recognized && caps is Map && caps['apply'] == true,
    );
  }

  Map<String, dynamic> toWire() => {
    'generation': generation,
    'active_mode': _interface,
    'stored': stored.toWire(),
  };
}
