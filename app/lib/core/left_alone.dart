import 'dart:convert';

import 'package:flutter/foundation.dart';
import 'package:shared_preferences/shared_preferences.dart';

/// Inputs nobody wants to hear about, such as a microphone known to be broken.
/// By the input of the mixer, so that it holds for a take and for a service.
class LeftAlone extends ChangeNotifier {
  LeftAlone._();
  static final instance = LeftAlone._();
  static const _key = 'openfader.recorder.checkLeft.v1';

  Set<String> _keys = const {};
  Set<String> get keys => _keys;
  Future<bool>? _read;

  /// False when they could not be read.
  Future<bool> load() => _read ??= _load();

  Future<bool> _load() async {
    try {
      final prefs = await SharedPreferences.getInstance();
      final saved = jsonDecode(prefs.getString(_key) ?? '[]');
      if (saved is List) {
        _keys = saved.whereType<String>().toSet();
        notifyListeners();
      }
      return true;
    } catch (_) {
      _read = null;
      return false;
    }
  }

  /// False when it holds only until the app quits.
  Future<bool> set(Iterable<String> keys, bool leave) async {
    final read = await load();
    _keys = leave ? {..._keys, ...keys} : _keys.difference(keys.toSet());
    notifyListeners();
    // What could not be read is not written over.
    if (!read) return false;
    try {
      final prefs = await SharedPreferences.getInstance();
      return await prefs.setString(_key, jsonEncode([..._keys]));
    } catch (_) {
      return false;
    }
  }
}
