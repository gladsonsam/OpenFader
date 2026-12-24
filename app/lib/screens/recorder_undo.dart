/// One change of the markers or the loop of a take, and how to take it back.
sealed class RecorderUndo {
  const RecorderUndo(this.takeId, this.label);
  final String takeId;

  /// Names the change on the key that takes it back.
  final String label;
}

class RecorderMarkerUndo extends RecorderUndo {
  const RecorderMarkerUndo(
    super.takeId,
    super.label, {
    required this.action,
    required this.args,
    this.name,
    this.frame,
  });

  /// What the recorder is asked for then.
  final String action;
  final Map<String, dynamic> args;

  /// The marker as this change left it, where that is known. When it is not
  /// so any more, someone else changed it since and keeps that.
  final String? name;
  final int? frame;
}

class RecorderLoopUndo extends RecorderUndo {
  const RecorderLoopUndo(
    super.takeId,
    super.label, {
    required this.range,
    required this.off,
    required this.newRange,
    required this.newOff,
    required this.frames,
  });

  /// The marked part before, and whether it did not repeat.
  final (int, int)? range;
  final bool off;

  /// The same as this change left it. When it is not so any more, someone else
  /// changed it since and keeps that.
  final (int, int)? newRange;
  final bool newOff;

  /// The length of the take.
  final int frames;
}

/// The changes that can be taken back, until the app quits.
class RecorderUndoSteps {
  static const _most = 100;
  final _steps = <RecorderUndo>[];

  void add(RecorderUndo step) {
    _steps.add(step);
    if (_steps.length > _most) _steps.removeAt(0);
  }

  /// The last one of a take. A change of another take would go unseen.
  RecorderUndo? last(String? takeId) =>
      _steps.where((step) => step.takeId == takeId).lastOrNull;

  void remove(RecorderUndo step) => _steps.remove(step);

  void forget(String takeId) =>
      _steps.removeWhere((step) => step.takeId == takeId);
}
