import 'package:flutter/foundation.dart';

import 'live_inserts.dart';
import 'plugin_rack.dart';

/// Why something was not done, as a sentence for the operator.
class PluginFailure implements Exception {
  final String message;
  const PluginFailure(this.message);
  @override
  String toString() => message;
}

/// The plugins of a recording take the place of those of the inputs, which
/// live inserts are using.
class InsertsInTheWay extends PluginFailure {
  const InsertsInTheWay()
    : super('Stop the live inserts to open these plugins.');
}

/// What the plugin screens need. Changes complete when the host has made
/// them and throw a [PluginFailure] when it has not.
abstract class PluginStore extends ChangeNotifier {
  PluginRack get rack;

  /// Why [rack] may be out of date. Null while the host answers.
  String? get problem;

  /// Something was sent and is not answered yet.
  bool get busy;

  /// The part of the processor that all plugins take, 0 to 1.
  ValueListenable<double> get load;

  /// The keys of the plugins added last on this computer, the newest first.
  List<String> get recent;

  LiveInserts get inserts;

  /// A screen that shows the rack is open, until [unwatch] for the same owner.
  /// The plugins of its [scope] stay loaded that long, unless a take is played.
  void watch(Object owner, {PluginScope? scope});
  void unwatch(Object owner);

  /// Loads the plugins of [scope]. Refused while a take is played, and with
  /// [InsertsInTheWay] while live inserts are on.
  Future<void> open(PluginScope scope);

  /// [again] also tries the files that failed before.
  Future<void> scan({bool again = false});
  Future<List<PluginRef>> catalog();

  /// Replaces the folders added by hand, and looks through them.
  Future<void> setFolders(List<String> own);

  Future<void> add(int channel, PluginRef plugin);
  Future<void> move(String slot, int index);
  Future<void> remove(String slot);
  Future<void> restart(String slot);
  Future<void> setBypass(String slot, bool bypass);
  Future<void> setChainOn(String chain, bool on);

  /// One chain for [channel] and the next one, or one for each again.
  Future<void> pair(int channel, bool on);
  Future<void> setWindow(String slot, bool open);

  /// Those that fit [slot], or all.
  Future<List<PluginPreset>> presets({String? slot});

  /// A name in use is refused unless [replace] is set.
  Future<void> savePlugin(String name, String slot, {bool replace = false});
  Future<void> saveChain(String name, String chain, {bool replace = false});
  Future<void> loadPlugin(String preset, String slot);
  Future<void> loadChain(String preset, int channel);
  Future<void> deletePreset(String preset);

  /// Returns how many chains did not fit here.
  Future<int> copyFrom(PluginScope scope);

  /// Puts a copy of [chain] on each of [channels] in place of what is there.
  /// One that does not fit says so on its channel.
  Future<void> copyChain(String chain, List<int> channels);
  Future<void> undo();
  Future<void> redo();

  /// The parameters of one plugin. The caller disposes them.
  PluginParams params(String slot);
}

/// The parameters of one plugin while they are on screen. Notifies when the
/// list changes or fails; a value that moves tells only its own control.
abstract class PluginParams extends ChangeNotifier {
  String get slot;

  /// Null before the first answer.
  List<PluginParam>? get list;
  String? get error;

  /// Why the last movement was not taken. Null after the next one.
  ValueListenable<String?> get refused;

  /// Asks again after a failure.
  void retry();

  /// [done] ends a movement, which is one step to undo.
  void move(PluginParam param, double value, {required bool done});
}
