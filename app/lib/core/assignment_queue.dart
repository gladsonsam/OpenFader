import 'package:flutter/foundation.dart';

import 'channel_name.dart';

typedef _Edit = ({ChannelNameTarget target, String id, bool value});

/// Puts channels in and out of groups as fast as they are tapped. The store
/// takes one change at a time, so the others wait here, also when the list
/// they were tapped in has closed.
class AssignmentQueue {
  final ChannelNameStore _store;
  AssignmentQueue._(this._store);

  static final _queues = Expando<AssignmentQueue>();
  static AssignmentQueue of(ChannelNameStore store) =>
      _queues[store] ??= AssignmentQueue._(store);

  final _waiting = <(int, String), _Edit>{};
  bool _running = false;

  /// Of the last tap, whose list is still open.
  ValueChanged<String>? _onError;

  /// Whether the change that the store has under way is one of these.
  bool get running => _running;

  /// Switches [target] in or out of the group [id], from what it will be after
  /// the taps before this one. [onError] gets what went wrong. What was still
  /// waiting then is dropped.
  void toggle(
    ChannelNameTarget target,
    String id,
    ValueChanged<String> onError,
  ) {
    final key = (target.channel, id);
    final before =
        _waiting[key]?.value ?? _store.assignmentForChannel(target, id);
    if (before == null) return;
    _waiting[key] = (target: target, id: id, value: !before);
    _onError = onError;
    if (!_running) _run();
  }

  Future<void> _run() async {
    _running = true;
    try {
      while (_waiting.isNotEmpty) {
        final MapEntry(:key, value: edit) = _waiting.entries.first;
        final now = _store.assignmentForChannel(edit.target, edit.id);
        if (now != edit.value) {
          final error = now == null
              ? 'The channel or connection changed.'
              : (await _store.assignChannel(
                  edit.target,
                  edit.id,
                  edit.value,
                  expected: now,
                )).error;
          if (error != null) {
            _waiting.clear();
            _onError?.call(error);
            return;
          }
        }
        // Another tap meanwhile keeps its place.
        if (_waiting[key] == edit) _waiting.remove(key);
      }
    } finally {
      _running = false;
      _onError = null;
    }
  }
}
