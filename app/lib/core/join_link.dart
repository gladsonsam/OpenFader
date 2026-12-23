import 'dart:convert';

import 'package:flutter/foundation.dart';

/// What a join code holds: where the host is, how to know it, and a secret that
/// works once. Any app or page can open such a link, so nothing in it is
/// trusted before the user agreed and the host proved who it is.
@immutable
class JoinLink {
  static const _scheme = 'openfader', _most = 4, _nameLength = 40;

  /// The addresses of one host, as it can be on more than one network.
  final List<String> hosts;
  final int port;

  /// Lowercase hexadecimal, both 32 bytes.
  final String fingerprint, secret;

  /// Only what the link says. The address tells more.
  final String name;

  JoinLink({
    required Iterable<String> hosts,
    required this.port,
    required this.fingerprint,
    required this.secret,
    required String name,
  }) : hosts = List.unmodifiable(hosts.take(_most)),
       name = _plain(name);

  static bool matches(String text) =>
      text.trim().toLowerCase().startsWith('$_scheme:');

  /// Throws a [FormatException] for anything that is not exactly such a link.
  static JoinLink parse(String text) {
    Never invalid() =>
        throw const FormatException('This is not a join code of OpenFader.');
    final uri = text.length > 600 ? null : Uri.tryParse(text.trim());
    if (uri == null ||
        uri.scheme != _scheme ||
        uri.host != 'join' ||
        uri.userInfo.isNotEmpty ||
        uri.hasPort ||
        uri.hasFragment ||
        uri.path != '' && uri.path != '/') {
      invalid();
    }
    final Map<String, List<String>> fields;
    try {
      fields = uri.queryParametersAll;
    } on ArgumentError {
      invalid();
    }
    if (fields.length != 5 || fields.values.any((v) => v.length != 1)) {
      invalid();
    }
    String field(String key) => fields[key]?.single ?? invalid();
    final hosts = field('h').split(',');
    final port = field('p');
    if (hosts.length > _most ||
        hosts.toSet().length != hosts.length ||
        !hosts.every(_isAddress) ||
        !RegExp(r'^[1-9][0-9]{0,4}$').hasMatch(port) ||
        int.parse(port) > 65535) {
      invalid();
    }
    return JoinLink(
      hosts: hosts,
      port: int.parse(port),
      fingerprint: _hex(field('f')) ?? invalid(),
      secret: _hex(field('s')) ?? invalid(),
      name: field('n'),
    );
  }

  static bool _isAddress(String host) {
    try {
      final parts = Uri.parseIPv4Address(host);
      return parts.join('.') == host &&
          parts.first != 0 &&
          parts.first < 224;
    } on FormatException {
      return false;
    }
  }

  static String? _hex(String value) {
    if (!RegExp(r'^[A-Za-z0-9_-]{43}$').hasMatch(value)) return null;
    try {
      return [
        for (final byte in base64Url.decode('$value='))
          byte.toRadixString(16).padLeft(2, '0'),
      ].join();
    } on FormatException {
      return null;
    }
  }

  static String _short(String hex) => base64Url
      .encode([
        for (var i = 0; i < hex.length; i += 2)
          int.parse(hex.substring(i, i + 2), radix: 16),
      ])
      .replaceAll('=', '');

  /// Without characters that are not seen or that turn the text around.
  static String _plain(String name) {
    final text = name
        .replaceAll(RegExp(r'[\p{C}\p{Z}]+', unicode: true), ' ')
        .trim();
    return text.characters(_nameLength);
  }

  Uri endpoint(String host) => Uri(scheme: 'https', host: host, port: port);

  @override
  String toString() => Uri(
    scheme: _scheme,
    host: 'join',
    queryParameters: {
      'h': hosts.join(','),
      'p': '$port',
      'f': _short(fingerprint),
      's': _short(secret),
      'n': name,
    },
  ).toString();
}

extension on String {
  String characters(int most) =>
      runes.length <= most ? this : String.fromCharCodes(runes.take(most));
}

/// A link that was opened and that nobody has dealt with yet.
final openedJoinLink = ValueNotifier<String?>(null);
