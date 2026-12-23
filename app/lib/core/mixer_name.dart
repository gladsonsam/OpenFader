import 'dart:convert';

import 'package:flutter/foundation.dart';

/// The live console's identity, independent of any saved connection label.
abstract interface class MixerNameStore implements Listenable {
  String get currentMixerName;
  String get currentMixerModel;
  String? get mixerNameUnavailable;

  /// Whether this mixer can be renamed at all.
  bool get mixerNameOffered;
  Future<MixerNameTarget> readMixerName();
  bool mixerNameIsCurrent(MixerNameTarget target);
  bool mixerNameChanged(MixerNameTarget target);
  Future<void> renameMixer(MixerNameTarget target, String name);
  void closeMixerName();
}

class MixerNameException implements Exception {
  final String message;
  const MixerNameException(this.message);
}

class MixerNameTarget {
  final int generation;
  final String name;
  final int maxBytes;
  final String? _alphabet;
  const MixerNameTarget._(
    this.generation,
    this.name,
    this.maxBytes,
    this._alphabet,
  );

  static MixerNameTarget? parse(Map<String, dynamic> result) {
    final snapshot = result['snapshot'];
    final rules = result['rules'];
    if (result['status'] != 'verified' || snapshot is! Map || rules is! Map) {
      return null;
    }
    final generation = snapshot['generation'];
    final name = snapshot['name'];
    final limit = rules['max_utf8_bytes'];
    final alphabet = rules['allowed_characters'];
    if (generation is! int ||
        generation < 0 ||
        name is! String ||
        limit is! int ||
        limit <= 0 ||
        !rules.containsKey('allowed_characters') ||
        alphabet != null && (alphabet is! String || alphabet.isEmpty) ||
        utf8.encode(name).length > limit ||
        _control.hasMatch(name)) {
      return null;
    }
    return MixerNameTarget._(generation, name, limit, alphabet as String?);
  }

  static final _control = RegExp(r'[\x00-\x1f\x7f-\x9f]');

  String? validate(String value) {
    if (value.trim().isEmpty) return 'Enter a mixer name.';
    if (utf8.encode(value).length > maxBytes) {
      return 'Use up to $maxBytes bytes.';
    }
    final allowed = _alphabet;
    if (_control.hasMatch(value) ||
        allowed != null &&
            value.runes.any(
              (rune) => !allowed.contains(String.fromCharCode(rune)),
            )) {
      return 'This mixer does not accept those characters.';
    }
    return null;
  }
}
