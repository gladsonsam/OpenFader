import 'package:flutter/foundation.dart';

/// The last faults of the app itself, for the diagnostics file. Only in memory,
/// and without messages, which can hold names or addresses.
abstract final class ErrorLog {
  static const _most = 20;
  static final _faults = <String, _Fault>{};

  static void watch() {
    final shown = FlutterError.onError;
    FlutterError.onError = (details) {
      _add(details.exception, details.stack);
      shown?.call(details);
    };
    PlatformDispatcher.instance.onError = (error, stack) {
      _add(error, stack);
      // It is still reported as before.
      return false;
    };
  }

  static List<Map<String, Object?>> get entries => [
    for (final fault in _faults.values)
      {
        'type': fault.type,
        'times': fault.times,
        'last': fault.last.toIso8601String(),
        'where': fault.where,
      },
  ];

  static void _add(Object error, StackTrace? stack) {
    final type = '${error.runtimeType}', where = _where(stack);
    final key = '$type\n${where.join('\n')}';
    // The latest comes last, and the oldest leaves first.
    final fault = _faults.remove(key) ?? _Fault(type, where);
    fault
      ..times += 1
      ..last = DateTime.now();
    _faults[key] = fault;
    if (_faults.length > _most) _faults.remove(_faults.keys.first);
  }

  static final _code = RegExp(
    r'package:[^\s)]+|main\.dart\.js[:\d]*|virt [0-9a-f]+',
  );

  /// Places in the code, without the folder or address they were loaded from.
  static List<String> _where(StackTrace? stack) => [
    for (final match in _code.allMatches('${stack ?? ''}').take(8)) match[0]!,
  ];
}

class _Fault {
  _Fault(this.type, this.where);
  final String type;
  final List<String> where;
  int times = 0;
  DateTime last = DateTime.now();
}
