import 'package:flutter/foundation.dart' show ValueListenable;
import 'package:flutter/widgets.dart';

import 'plugin_rack.dart';

/// The channels that plugins can be put on.
@immutable
class PluginTarget {
  final PluginScope scope;

  /// The name of the recording, or of the inputs.
  final String title;
  final int channels;

  /// By channel, counted from 0. Not every channel has one.
  final Map<int, String> names;

  /// Where plugins can be copied from, with names.
  final List<(PluginScope, String)> others;
  const PluginTarget({
    required this.scope,
    required this.title,
    required this.channels,
    this.names = const {},
    this.others = const [],
  });

  String nameOf(int channel) => names[channel] ?? 'Channel ${channel + 1}';
}

/// The way from the rest of the app to the plugins. There is none on devices
/// that cannot run them, and their builds leave out everything behind it.
abstract class PluginAccess implements Listenable {
  /// False hides everything about plugins.
  bool get available;

  /// Called from the loop of the shell.
  void tick();

  /// All channels of [target] with their plugins.
  Widget view(PluginTarget target);

  /// A live insert is on, or was muted: the way to turn all off has to be in
  /// reach on every page, as [stopKey] in the toolbar or as [stopBar].
  ValueListenable<bool> get live;
  Widget stopKey();
  Widget stopBar();

  /// The recorder track that carries the mixer channel [strip], as the host
  /// reports it. Null when it carries none.
  int? trackOf(Map recorder, List<Map> takes, int strip);

  /// The plugins on one track of what the recorder has loaded.
  Future<void> openTrack(
    BuildContext context,
    Map recorder,
    List<Map> takes,
    int track,
  );
  void dispose();
}
