import 'package:flutter/foundation.dart' show Listenable;

import '../mixer/custom_buttons.dart';
import 'fx_store.dart';
import 'recorder_buttons.dart';
import 'scenes_store.dart';

/// What buttons on the mixer page can do with the effects, the library
/// and the recorder.
class ShellButtonTargets implements ButtonTargets {
  final ShellFxStore _fx;
  final ShellScenesStore _scenes;
  final RecorderButtons? _recorder;
  ShellButtonTargets(this._fx, this._scenes, [this._recorder]);

  @override
  late final Listenable changes = Listenable.merge([
    _fx,
    _scenes,
    ?_recorder,
  ]);

  @override
  List<ButtonTarget> get targets => [
    ..._fx.buttonTargets,
    ..._scenes.buttonTargets,
    ...?_recorder?.targets,
  ];
}
