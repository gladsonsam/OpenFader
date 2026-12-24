import 'package:flutter/foundation.dart'
    show Listenable, ValueListenable, mapEquals;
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

/// Which channel is open on the plugin page, and how to leave it.
class PluginPlace {
  /// The chosen channel, counted from 0.
  final channel = ValueNotifier(0);

  /// Goes that many rows down the list. Set by the page while it is there.
  void Function(int by)? step;

  /// The page shows one side at a time.
  bool narrow = false;

  /// Where the page has room for one side only: whether that is the chosen
  /// channel rather than the list.
  final opened = ValueNotifier(false);
  void open(int next) {
    channel.value = next;
    opened.value = true;
  }

  /// One step back inside the page. False where only leaving it is left.
  bool back() {
    if (!narrow || !opened.value) return false;
    opened.value = false;
    return true;
  }

  void dispose() {
    channel.dispose();
    opened.dispose();
  }
}

/// The way to stop the live inserts of the audio host from every page, as
/// [stopKey] in a toolbar or as [stopBar].
abstract class InsertStop {
  /// The way has to be in reach: one is on, or nobody knows. Never on a device
  /// that may not use the recorder.
  ValueListenable<bool> get live;

  /// Some stopped by themselves. The same key says why, quietly.
  ValueListenable<bool> get ended;

  /// Stops them. Says why and returns false when that is not confirmed.
  Future<bool> stop(BuildContext context);
  Widget stopKey();
  Widget stopBar();
}

extension InsertStopShown on InsertStop {
  /// The key has something to say.
  bool get shown => live.value || ended.value;
  Listenable get changes => Listenable.merge([live, ended]);
}

enum PluginMark { none, plugins, trouble }

/// What the pages of the recorder and the mixer show about plugins. Equal for
/// as long as they show the same.
@immutable
class PluginOverview {
  /// False hides everything about plugins.
  final bool available;

  /// There are plugins on this computer.
  final bool found;
  final PluginScope? _scope;
  final Map<int, PluginMark> _marks;
  final Map<PluginScope, Set<int>>? _racks;
  const PluginOverview({
    this.available = false,
    this.found = false,
    PluginScope? scope,
    Map<int, PluginMark> marks = const {},
    Map<PluginScope, Set<int>>? racks,
  }) : _scope = scope,
       _marks = marks,
       _racks = racks;

  factory PluginOverview.of(PluginRack rack) => PluginOverview(
    available: rack.available,
    found: rack.scan.found > 0,
    scope: rack.scope,
    marks: {
      for (final chain in rack.chains)
        if (chain.slots.isNotEmpty)
          for (final channel in chain.channels)
            channel: chain.troubled ? PluginMark.trouble : PluginMark.plugins,
    },
    racks: rack.racks,
  );

  /// The channels of [scope] that have plugins.
  Map<int, PluginMark> marksOf(PluginScope scope) => !available
      ? const {}
      : scope == _scope
      ? _marks
      : {
          for (final channel in _racks?[scope] ?? const <int>{})
            channel: PluginMark.plugins,
        };

  @override
  bool operator ==(Object other) =>
      other is PluginOverview &&
      other.available == available &&
      other.found == found &&
      other._scope == _scope &&
      mapEquals(other._marks, _marks) &&
      sameRacks(other._racks, _racks);
  @override
  int get hashCode => Object.hash(available, found, _scope, _marks.length);
}

/// The way from the rest of the app to the plugins. There is none on devices
/// that cannot run them, and their builds leave out everything behind it.
abstract class PluginAccess implements InsertStop {
  ValueListenable<PluginOverview> get overview;

  /// Called from the loop of the shell.
  void tick();

  /// All channels of [target] with their plugins. [onClose] leaves the page.
  Widget view(
    PluginTarget target, {
    required PluginPlace place,
    required VoidCallback onClose,
  });

  /// One step back in what [view] shows.
  Future<void> undo(BuildContext context);
  Future<void> redo(BuildContext context);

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
