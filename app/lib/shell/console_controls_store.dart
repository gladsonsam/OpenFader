import 'dart:async';

import '../core/access_limits.dart';
import '../core/console_controls.dart';
import '../core/inner_words.dart';
import '../core/plain_error.dart';
import '../engine.dart';
import 'store_adapter.dart';

class _Write {
  final done = Completer<String?>();

  void finish(String? message) {
    if (!done.isCompleted) done.complete(message);
  }
}

class ShellConsoleControlsStore extends ShellStoreAdapter
    implements ConsoleControlsStore {
  ShellConsoleControlsStore(super.app);

  final _clock = Stopwatch()..start();
  final _prefix = DateTime.now().microsecondsSinceEpoch;
  final Map<String, _Write> _writes = {};
  final Map<String, Object?> _sent = {};
  List<ConsoleControlItem> _items = const [];
  ConsoleControlLayout _layout = ConsoleControlLayout.standard;
  Object? _session;
  int _proofRevision = -1;
  String _path = '/';

  /// Names of the pages seen so far.
  final _labels = <String, String>{};
  String? _readId, _reason, _receipt;
  int _serial = 0, _readStarted = 0, _lastRead = -1000;

  Object get _currentSession =>
      (engine.driver, engine.session, engine.syncEpoch);
  bool get _editable =>
      engine.connected &&
      engine.capsReady &&
      AccessFamily.values.every(app.accessFamilyAllowed) &&
      engine.strips.every((s) => app.accessTargetAllowed(s.key)) &&
      engine.locks.values.every((owner) => owner == engine.clientId);

  @override
  List<ConsoleControlItem> get items => _items;
  @override
  ConsoleControlLayout get layout => _layout;
  @override
  List<ConsoleControlCrumb> get breadcrumbs {
    final parts = _path.split('/').where((p) => p.isNotEmpty).toList();
    return [
      const ConsoleControlCrumb(label: 'Console', path: '/'),
      for (var n = 0; n < parts.length; n++)
        if ('/${parts.take(n + 1).join('/')}' case final path)
          ConsoleControlCrumb(label: _labels[path] ?? parts[n], path: path),
    ];
  }

  @override
  bool get loading => _readId != null && _items.isEmpty;
  @override
  String? get unavailableReason => !engine.connected
      ? 'Connect to a mixer to read its console controls.'
      : _reason ?? (_items.isEmpty ? null : _restriction);

  /// Why nothing can be changed now.
  String? get _restriction => _editable
      ? null
      : app.blockedAccess.isNotEmpty
      ? 'View only while access limits are on.'
      : engine.locks.values.any((owner) => owner != engine.clientId)
      ? 'Another device has locked a channel.'
      : 'View only.';
  @override
  String? get receipt => _receipt;
  @override
  Map<String, Object?> get sent => _sent;

  void _sync() {
    if (_session != _currentSession) {
      _session = _currentSession;
      _items = const [];
      _layout = ConsoleControlLayout.standard;
      _path = '/';
      _labels.clear();
      _readId = null;
      _reason = null;
      _receipt = null;
      _lastRead = -1000;
      for (final write in _writes.values) {
        write.finish('The connection changed. Open this again.');
      }
      _writes.clear();
    }
    if (_proofRevision != engine.nativeProofRevision) {
      // Some setting changed. The list stays while it is read again, because
      // the mixer still compares the value of a control before it changes it.
      _proofRevision = engine.nativeProofRevision;
      _readId = null;
      _lastRead = -1000;
    }
    final response = engine.consoleControlNodes.remove(_readId);
    if (response != null) {
      _readId = null;
      final node = response['node'];
      if (node is Map && node['path'] == _path && node['items'] is List) {
        // A page that could not be read does not say its own name.
        if (node['label'] case final String label
            when response['error'] == null) {
          _labels[_path] = label;
        }
        _reason = switch (response['error'] ?? node['unavailable_reason']) {
          final String reason => plainMessage(reason),
          _ => null,
        };
        _layout = switch (node['layout']) {
          'recorder' => ConsoleControlLayout.recorder,
          'list' => ConsoleControlLayout.list,
          _ => ConsoleControlLayout.standard,
        };
        _items = (node['items'] as List)
            .whereType<Map>()
            .map((row) => _item(row))
            .toList(growable: false);
        for (final item in _items) {
          if (item.kind == ConsoleControlKind.branch) {
            _labels[item.path] = item.label;
          }
        }
      } else {
        _reason = 'These settings could not be read. Refresh them.';
        _items = const [];
        _layout = ConsoleControlLayout.standard;
      }
    }
    for (final id in _writes.keys.toList()) {
      final result = engine.consoleControlResults.remove(id);
      if (result == null) continue;
      final status = result['status'];
      final write = _writes.remove(id)!;
      _receipt = switch (status) {
        // The new value on the page says it.
        'verified' => null,
        'accepted' || 'uncertain' => '$notConfirmed Refresh to check it.',
        _ => switch (result['message']) {
          final String reason => plainMessage(reason),
          _ => 'The mixer did not accept that change.',
        },
      };
      final control = result['control'];
      if (status == 'verified' && control is Map) {
        final updated = _item(control);
        // A reading that began before this shows the old value.
        _readId = null;
        _items = [
          for (final row in _items) row.path == updated.path ? updated : row,
        ];
      }
      _lastRead = -1000;
      write.finish(_receipt);
    }
  }

  ConsoleControlItem _item(Map raw) {
    final kind = ConsoleControlKind.values
        .where((k) => k.name == raw['kind'])
        .firstOrNull;
    final choices = raw['choices'];
    final valueKnown = raw.containsKey('value');
    final reason = switch (raw['unavailable_reason']) {
      final String said => hasInnerWords(said) ? 'Not available here.' : said,
      _ => kind == null ? 'Not available here.' : null,
    };
    return ConsoleControlItem(
      path: raw['path'] as String? ?? '',
      label: raw['label'] as String? ?? '',
      kind: kind ?? ConsoleControlKind.text,
      session: _currentSession,
      revision: raw['revision'],
      model: raw['model'],
      value: raw['value'],
      valueKnown: valueKnown,
      readOnly:
          !_editable ||
          raw['read_only'] != false ||
          reason != null ||
          raw['revision'] == null,
      unavailableReason: reason,
      unit: raw['unit'] as String?,
      min: raw['min'] as num?,
      max: raw['max'] as num?,
      step: raw['step'] as num?,
      role: raw['role'] as String?,
      group: raw['group'] as String? ?? '',
      choices: choices is List
          ? [
              for (final choice in choices.whereType<Map>())
                if (choice['label'] is String && choice.containsKey('value'))
                  ConsoleControlChoice(
                    label: choice['label'] as String,
                    value: choice['value'],
                  ),
            ]
          : const [],
    );
  }

  @override
  void forwardChange() {
    _sync();
    super.forwardChange();
  }

  @override
  void open(String path) {
    _sync();
    if (!path.startsWith('/') || path.length > 512) return;
    _path = path;
    _items = const [];
    _reason = null;
    _readId = null;
    refresh();
  }

  @override
  void refresh() {
    _sync();
    if (isDisposed || !engine.connected || _readId != null) return;
    _readId = 'console-$_prefix-${++_serial}';
    _readStarted = _lastRead = _clock.elapsedMilliseconds;
    send(Cmds.consoleControls(_readId!, _path));
    notifyListeners();
  }

  void poll() {
    if (isDisposed) return;
    _sync();
    final now = _clock.elapsedMilliseconds;
    if (_readId != null && now - _readStarted > 15000) {
      _readId = null;
      _reason = 'These settings could not be read. Refresh them.';
      notifyListeners();
    }
    if (_writes.isEmpty && now - _lastRead >= 1000) refresh();
  }

  @override
  Future<String?> write(ConsoleControlItem captured, Object? value) async {
    final path = captured.path;
    if (isDisposed || _sent.containsKey(path)) return null;
    _sent[path] = value;
    notifyListeners();
    try {
      return await _write(captured, value);
    } finally {
      _sent.remove(path);
      if (!isDisposed) notifyListeners();
    }
  }

  Future<String?> _write(ConsoleControlItem captured, Object? value) async {
    _sync();
    final revision = captured.revision;
    // One at a time.
    while (_writes.isNotEmpty) {
      final before = _writes.values.first;
      await before.done.future;
      if (isDisposed) return null;
      _sync();
    }
    final epoch = engine.syncEpoch;
    if (isDisposed ||
        !_editable ||
        epoch == null ||
        captured.session != _currentSession ||
        captured.readOnly ||
        revision == null) {
      return 'The connection or access changed. Refresh first.';
    }
    final id = 'console-$_prefix-${++_serial}';
    final pending = _writes[id] = _Write();
    send(Cmds.consoleControlSet(id, epoch, captured.path, value, revision));
    try {
      return await pending.done.future.timeout(const Duration(seconds: 30));
    } on TimeoutException {
      _writes.remove(id);
      _receipt = '$notConfirmed Refresh to check it.';
      pending.finish(_receipt);
      notifyListeners();
      return _receipt;
    }
  }

  @override
  void dispose() {
    for (final write in _writes.values) {
      write.finish('This was closed. Check the mixer before you try again.');
    }
    _writes.clear();
    _clock.stop();
    super.dispose();
  }
}
