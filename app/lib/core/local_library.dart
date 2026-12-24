// Engine-owned local library protocol. This state outlives desk/RTA sessions.
import 'plain_error.dart';

enum LocalLibraryMode { memory, device }

enum LocalLibraryHealth { ready, error, uncertain }

enum LocalLibraryResultStatus { committed, rejected, uncertain }

bool _unsigned(Object? value) => value is int && value >= 0;
bool _optionalString(Object? value) => value == null || value is String;
LocalLibraryMode? _mode(Object? value) => switch (value) {
      'memory' => LocalLibraryMode.memory,
      'device' => LocalLibraryMode.device,
      _ => null,
    };

class LocalLibraryStatus {
  final LocalLibraryMode mode;
  final LocalLibraryHealth status;
  final int revision;
  final String? error;

  /// What became of a damaged file at the last start.
  final String? notice;
  final int? bytes;
  final bool moveNamed;
  final bool deleteEmptyShow;
  final bool guardedRecall;

  /// Whether it can be read out and added to as one document.
  final bool document;

  /// Whether a show can keep channels and mixes out of its recalls.
  final bool protect;

  /// Whether the prepared shows can be read out and put back.
  final bool prepared;
  const LocalLibraryStatus._(this.mode, this.status, this.revision, this.error,
      this.notice, this.bytes, this.moveNamed, this.deleteEmptyShow, this.guardedRecall,
      this.document, this.protect, this.prepared);

  static LocalLibraryStatus? fromJson(Map<String, dynamic> frame) {
    final mode = _mode(frame['mode']);
    final status = switch (frame['status']) {
      'ready' => LocalLibraryHealth.ready,
      'error' => LocalLibraryHealth.error,
      'uncertain' => LocalLibraryHealth.uncertain,
      _ => null,
    };
    if (frame['type'] != 'local_library_status' ||
        mode == null ||
        status == null ||
        !_unsigned(frame['revision']) ||
        !_optionalString(frame['error']) ||
        !_optionalString(frame['notice']) ||
        (frame['bytes'] != null && !_unsigned(frame['bytes'])) ||
        (mode == LocalLibraryMode.memory && frame['bytes'] != null)) {
      return null;
    }
    return LocalLibraryStatus._(
        mode,
        status,
        frame['revision'] as int,
        frame['error'] as String?,
        frame['notice'] as String?,
        frame['bytes'] as int?,
        frame['move_named'] == true,
        frame['delete_empty_show'] == true,
        frame['guarded_recall'] == true,
        frame['document'] == true,
        frame['protect'] == true,
        frame['prepared'] == true);
  }

  @override
  bool operator ==(Object other) =>
      other is LocalLibraryStatus &&
      other.mode == mode &&
      other.status == status &&
      other.revision == revision &&
      other.error == error &&
      other.notice == notice &&
      other.bytes == bytes &&
      other.moveNamed == moveNamed &&
      other.deleteEmptyShow == deleteEmptyShow &&
      other.guardedRecall == guardedRecall &&
      other.document == document &&
      other.protect == protect &&
      other.prepared == prepared;
  @override
  int get hashCode =>
      Object.hash(mode, status, revision, error, notice, bytes, moveNamed,
          deleteEmptyShow, guardedRecall, document, protect, prepared);
}

/// An exact local target. A named scene and a numbered snapshot may share
/// the same name, and either can be replaced in another library revision.
class LocalRecallTarget {
  const LocalRecallTarget(this.revision, this.name, {this.number, this.show});
  final int revision;
  final String name;
  final int? number;
  final String? show;

  Map<String, dynamic> toJson() => {
        'revision': revision,
        'name': name,
        'number': ?number,
        'show': ?show,
      };

  bool matches(Object? scene) =>
      scene is Map &&
      scene.length == 3 &&
      scene['revision'] is int &&
      scene['revision'] == revision &&
      scene['name'] == name &&
      (number != null
          ? scene['number'] is int && scene['number'] == number
          : show != null && scene['show'] == show);
}

/// A setting that is not as saved. One without a strip belongs to the mixer.
typedef SettingLeft = ({int? strip, String field});

enum LocalRecallStatus { success, partial, refused, unconfirmed }

class LocalRecallResult {
  const LocalRecallResult._(this.status, this.overrides, this.message,
      [this.skipped = const [], this.kept = 0, this.missed = const [],
      this.unchecked = false, this.wrong = const []]);
  const LocalRecallResult.refused(String reason)
      : this._(LocalRecallStatus.refused, 0, reason);
  const LocalRecallResult.unconfirmed()
      : this._(LocalRecallStatus.unconfirmed, 0, null);

  final LocalRecallStatus status;
  final int overrides;

  /// Saved settings that the connected mixer has no hardware for.
  final List<String> skipped;

  /// Levels that somebody moved while they were on their way.
  final int kept;

  /// Strips whose level or mute is not the saved one after the recall. When it
  /// ended half way, the ones that it was to open and that are muted.
  final List<int> missed;

  /// The mixer did not answer when they were read back.
  final bool unchecked;

  /// Other settings that are not as saved after the recall.
  final List<SettingLeft> wrong;
  final String? message;

  /// Only an exact terminal engine receipt can release a dispatched recall.
  /// Timeout and loss of authority are local outcomes, never wire statuses.
  static LocalRecallResult? fromJson(Map<String, dynamic> frame,
      String requestId, String driver, int epoch, LocalRecallTarget target) {
    final revision = frame['revision'];
    final message = frame['message'];
    final locks = frame['overrode_locks'];
    final skipped = frame['skipped'] ?? const [];
    final kept = frame['kept_levels'] ?? 0;
    final missed = frame['missed'] ?? const [];
    final wrong = frame['wrong'] ?? const [];
    if (frame['type'] != 'local_library_recall_result' ||
        frame['request_id'] != requestId ||
        frame['driver'] != driver ||
        frame['epoch'] is! int ||
        frame['epoch'] != epoch ||
        !target.matches(frame['scene']) ||
        !_unsigned(revision) ||
        !_unsigned(kept) ||
        missed is! List ||
        missed.any((n) => n is! int || n < 0) ||
        wrong is! List ||
        wrong.any((s) => s is! Map || s['field'] is! String ||
            s['ch'] != null && !_unsigned(s['ch'])) ||
        skipped is! List ||
        skipped.any((s) => s is! String || s.trim().isEmpty) ||
        locks is! List ||
        locks.any((n) => n is! int || n < 0 || n > 65535) ||
        locks.toSet().length != locks.length) {
      return null;
    }
    if (frame['status'] == 'success' && message == null &&
        revision == target.revision) {
      return LocalRecallResult._(LocalRecallStatus.success, locks.length, null,
          skipped.cast<String>(), kept as int, missed.cast<int>(),
          frame['unchecked'] == true, [
            for (final s in wrong.cast<Map>())
              (strip: s['ch'] as int?, field: s['field'] as String),
          ]);
    }
    if (message is! String || message.trim().isEmpty || locks.isNotEmpty) {
      return null;
    }
    return switch (frame['status']) {
      'partial' when revision == target.revision =>
        LocalRecallResult._(LocalRecallStatus.partial, 0, message, const [], 0,
            missed.cast<int>()),
      'refused' => LocalRecallResult.refused(message),
      _ => null,
    };
  }
}

class LocalLibraryAction {
  final String operation;
  final int? number;
  final String? show;
  final String? name;
  final int? from;
  final int? to;
  final String? target;
  final Map<String, dynamic>? document;
  final List<String>? strips;
  const LocalLibraryAction._(this.operation,
      {this.number, this.show, this.name, this.from, this.to, this.target,
      this.document, this.strips});

  /// Recalls from [show] leave exactly these strips as they are.
  const LocalLibraryAction.protect(String show, List<String> strips)
      : this._('protect', show: show, strips: strips);

  /// Adds the shows and snapshots of a document beside the present ones.
  const LocalLibraryAction.import(Map<String, dynamic> document)
      : this._('import', document: document);
  factory LocalLibraryAction.save(int number, String name) =>
      LocalLibraryAction._numbered('save', number, name);
  factory LocalLibraryAction.rename(int number, String name) =>
      LocalLibraryAction._numbered('rename', number, name);
  factory LocalLibraryAction.delete(int number) =>
      LocalLibraryAction._numbered('delete', number, null);
  factory LocalLibraryAction._numbered(String op, int number, String? name) {
    if (number < 1 || number > 999) throw ArgumentError.value(number, 'number');
    if (name != null && name.trim().isEmpty) {
      throw ArgumentError.value(name, 'name');
    }
    return LocalLibraryAction._(op, number: number, name: name);
  }
  const LocalLibraryAction.clearNumbered() : this._('clear_numbered');
  factory LocalLibraryAction.capture(String show, String name) =>
      LocalLibraryAction._named('capture', show, name);
  factory LocalLibraryAction.deleteNamed(String show, String name) =>
      LocalLibraryAction._named('delete_named', show, name);
  factory LocalLibraryAction.deleteEmptyShow(String show) {
    if (show.trim().isEmpty || show.trim() != show) {
      throw ArgumentError.value(show, 'show');
    }
    return LocalLibraryAction._('delete_empty_show', show: show);
  }
  factory LocalLibraryAction._named(String op, String show, String name) {
    if (show.trim().isEmpty || name.trim().isEmpty) {
      throw ArgumentError('Empty show or scene name');
    }
    return LocalLibraryAction._(op, show: show, name: name);
  }

  // UI indices are zero-based. Bind both endpoints to the displayed order.
  factory LocalLibraryAction.moveNamed(
      String show, List<String> order, int from, int to) {
    RangeError.checkValidIndex(from, order);
    RangeError.checkValidIndex(to, order);
    if (show.trim().isEmpty ||
        order[from].trim().isEmpty ||
        order[to].trim().isEmpty ||
        order[from] == order[to]) {
      throw ArgumentError('This scene cannot be moved there.');
    }
    return LocalLibraryAction._('move_named',
        show: show,
        name: order[from],
        from: from + 1,
        to: to + 1,
        target: order[to]);
  }

  const LocalLibraryAction.reset() : this._('reset');
  static const operations = {
    'save',
    'rename',
    'delete',
    'clear_numbered',
    'capture',
    'delete_named',
    'delete_empty_show',
    'move_named',
    'protect',
    'import',
    'reset'
  };
  Map<String, Object> toJson() => {
        'op': operation,
        'n': ?number,
        'show': ?show,
        'name': ?name,
        'from': ?from,
        'to': ?to,
        'target': ?target,
        'document': ?document,
        'strips': ?strips,
      };
}

class LocalLibraryResult {
  final String requestId;
  final String operation;
  final int revision;
  final LocalLibraryResultStatus status;
  final LocalLibraryMode mode;
  final String? error;
  const LocalLibraryResult._(this.requestId, this.operation, this.revision,
      this.status, this.mode, this.error);

  static LocalLibraryResult? fromJson(Map<String, dynamic> frame) {
    final mode = _mode(frame['mode']);
    final status = switch (frame['status']) {
      'committed' => LocalLibraryResultStatus.committed,
      'rejected' => LocalLibraryResultStatus.rejected,
      'uncertain' => LocalLibraryResultStatus.uncertain,
      _ => null,
    };
    if (frame['type'] != 'local_library_result' ||
        mode == null ||
        status == null ||
        frame['request_id'] is! String ||
        (frame['request_id'] as String).isEmpty ||
        !LocalLibraryAction.operations.contains(frame['operation']) ||
        !_unsigned(frame['revision']) ||
        !_optionalString(frame['error'])) {
      return null;
    }
    return LocalLibraryResult._(
        frame['request_id'] as String,
        frame['operation'] as String,
        frame['revision'] as int,
        status,
        mode,
        frame['error'] as String?);
  }
}

/// Only [result] is engine authority; a transport/deadline cancellation cannot
/// turn submission or a refreshed list into proof that a write committed.
class LocalLibraryCompletion {
  final LocalLibraryResult? result;
  final String? interruption;
  final bool dispatched;
  const LocalLibraryCompletion.result(LocalLibraryResult value)
      : result = value,
        interruption = null,
        dispatched = true;
  const LocalLibraryCompletion.interrupted(String message)
      : result = null,
        interruption = message,
        dispatched = true;
  const LocalLibraryCompletion.notDispatched(String message)
      : result = null,
        interruption = message,
        dispatched = false;
  bool get committed => result?.status == LocalLibraryResultStatus.committed;
  String get message {
    final value = result;
    if (value == null) {
      return dispatched
          ? '$interruption The change may have been saved. Check the list.'
          : interruption!;
    }
    final reason = plainError(value.error, fallback: '');
    final detail = reason.isEmpty ? '' : ' $reason';
    return switch (value.status) {
      LocalLibraryResultStatus.committed => value.mode ==
              LocalLibraryMode.device
          ? 'Change saved on this device.'
          : 'This is lost when OpenFader closes. It could not be saved here.',
      LocalLibraryResultStatus.rejected
          when value.error?.startsWith('Could not save') == true =>
        '${plainError(value.error).replaceFirst(RegExp(r'\.$'), '')}.',
      LocalLibraryResultStatus.rejected => 'The change was not made.$detail',
      LocalLibraryResultStatus.uncertain =>
        'The change may have been saved. Check the list.$detail',
    };
  }
}
