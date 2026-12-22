import 'package:flutter/foundation.dart' show Listenable;

import '../mixer/custom_buttons.dart';
import 'fx_store.dart';
import 'scenes_store.dart';

/// What buttons on the mixer page can do with the effects and the library.
class ShellButtonTargets implements ButtonTargets {
  final ShellFxStore _fx;
  final ShellScenesStore _scenes;
  ShellButtonTargets(this._fx, this._scenes);

  @override
  late final Listenable changes = Listenable.merge([_fx, _scenes]);

  @override
  List<ButtonTarget> get targets => [
    ..._fx.buttonTargets,
    ..._scenes.buttonTargets,
  ];
}
