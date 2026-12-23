import 'package:material_ui/material_ui.dart';

import '../core/live_inserts.dart';
import '../core/plugin_access.dart';
import '../core/plugin_rack.dart';
import '../core/plugin_store.dart';
import '../ui/console.dart';

/// Makes a change and says why when it was not made.
Future<bool> changePlugins(
  BuildContext context,
  Future<void> Function() change,
) async {
  try {
    await change();
    return true;
  } on PluginFailure catch (failure) {
    if (context.mounted) {
      showConsoleFeedback(context, failure.message, problem: true);
    }
    return false;
  }
}

String pluginDelay(double ms) => ms < .05
    ? 'No delay'
    : '${ms < 10 ? ms.toStringAsFixed(1) : ms.round()} ms';

String pluginLoad(double load) =>
    load > 0 && load < .005 ? 'under 1% load' : '${(load * 100).round()}% load';

/// What needs attention on a channel, in a word or two. Null when all is well.
String? pluginMark(PluginChain chain) {
  final missing = chain.slots.where((slot) => slot.missing).length;
  if (chain.state == PluginChainState.replaced) return 'Plugins stopped';
  if (missing > 0) {
    return missing == 1 ? 'Not installed' : '$missing not installed';
  }
  if (chain.error != null || chain.slots.any((slot) => slot.error != null)) {
    return 'Has a problem';
  }
  return null;
}

/// The frame of every plugin window: a list that scrolls, between its title
/// and its [actions]. Always of one size, so searching moves nothing.
class PluginDialog extends StatelessWidget {
  final String title;
  final String? detail;
  final Widget child;
  final List<Widget> actions;

  /// What is on stays in sight above everything else.
  final LiveInserts inserts;
  const PluginDialog({
    super.key,
    required this.title,
    required this.child,
    required this.inserts,
    this.detail,
    this.actions = const [],
  });

  static const _width = 760.0, _height = 680.0;

  @override
  Widget build(BuildContext context) => ConsoleToolPanel(
    title: title,
    header: PluginTitle(title: title, detail: detail),
    maxWidth: _width,
    height: _height,
    leastHeight: AppDesign.touchTarget * 8,
    keys: actions,
    children: [
      Expanded(
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            LiveInsertBar(inserts: inserts),
            Expanded(child: child),
          ],
        ),
      ),
    ],
  );
}

/// How many live inserts are on, in words.
String _liveInserts(LiveInserts inserts) {
  final known = inserts.state?.inserts ?? const <LiveInsert>[];
  final on = known.where((insert) => insert.on).length;
  if (on > 1) return '$on live inserts are on';
  if (on == 1) return '1 live insert is on';
  if (inserts.active) return 'A live insert may be starting';
  return known.length > 1
      ? 'Live inserts were muted'
      : 'A live insert was muted';
}

/// Turns every live insert off, for as long as one is on, starting or muted.
/// Nothing disables it. After that it says why they ended.
class LiveInsertBar extends StatelessWidget {
  final LiveInserts inserts;
  const LiveInsertBar({super.key, required this.inserts});

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: inserts,
    builder: (context, _) {
      if (!inserts.live.value) return LiveInsertNote(inserts: inserts);
      return Padding(
        padding: const EdgeInsets.only(bottom: AppDesign.spaceMd),
        child: ConsoleSections(
          children: [
            Padding(
              padding: AppDesign.controlPadding,
              child: Row(
                spacing: AppDesign.spaceSm,
                children: [
                  Icon(
                    Icons.volume_up_outlined,
                    size: AppDesign.iconSize,
                    color: consoleTextColor(context, ConsoleTextTone.warning),
                  ),
                  Expanded(
                    child: ConsoleText(
                      _liveInserts(inserts),
                      role: ConsoleTextRole.controlLabel,
                      weight: FontWeight.w600,
                      maxLines: 2,
                      overflow: TextOverflow.ellipsis,
                    ),
                  ),
                  ConsoleKey(
                    label: 'All off',
                    semanticLabel: 'Turn all live inserts off',
                    tone: ConsoleKeyTone.danger,
                    on: true,
                    onPressed: () => changePlugins(context, inserts.allOff),
                  ),
                ],
              ),
            ),
          ],
        ),
      );
    },
  );
}

/// Why the live inserts ended when nobody turned them off.
class LiveInsertNote extends StatelessWidget {
  final LiveInserts inserts;
  const LiveInsertNote({super.key, required this.inserts});

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: inserts,
    builder: (context, _) {
      final error = inserts.live.value ? null : inserts.state?.error;
      return error == null
          ? const SizedBox.shrink()
          : PluginNote(title: 'Live inserts ended', text: error);
    },
  );
}

/// The same as [LiveInsertBar] as one key of the toolbar.
class LiveInsertKey extends StatelessWidget {
  final LiveInserts inserts;
  const LiveInsertKey({super.key, required this.inserts});

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: inserts,
    builder: (context, _) {
      final text = _liveInserts(inserts);
      final wide =
          MediaQuery.sizeOf(context).width >=
          AppDesign.compactToolbarBreakpoint;
      return Tooltip(
        message: text,
        excludeFromSemantics: true,
        child: ConsoleKey(
          label: 'Stop inserts',
          semanticLabel: '$text. Turn all off',
          icon: wide ? Icons.volume_up_outlined : null,
          tone: ConsoleKeyTone.danger,
          on: true,
          horizontalPadding: AppDesign.spaceSm,
          onPressed: () => changePlugins(context, inserts.allOff),
        ),
      );
    },
  );
}

/// A name with a line of facts under it, each cut off where it is too long.
class PluginTitle extends StatelessWidget {
  final String title;
  final String? detail;
  final ConsoleTextRole role;
  final ConsoleTextTone tone;
  const PluginTitle({
    super.key,
    required this.title,
    this.detail,
    this.role = ConsoleTextRole.sectionTitle,
    this.tone = ConsoleTextTone.muted,
  });

  @override
  Widget build(BuildContext context) => Column(
    mainAxisSize: MainAxisSize.min,
    crossAxisAlignment: CrossAxisAlignment.start,
    children: [
      ConsoleText(
        title,
        role: role,
        maxLines: 1,
        overflow: TextOverflow.ellipsis,
      ),
      if (detail case final detail?)
        ConsoleText(
          detail,
          role: ConsoleTextRole.smallLabel,
          tone: tone,
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
        ),
    ],
  );
}

/// Something that is wrong, with the next step, on a surface of its own.
class PluginNote extends StatelessWidget {
  final String title;
  final String text;
  final Widget? action;
  const PluginNote({
    super.key,
    required this.title,
    required this.text,
    this.action,
  });

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.only(bottom: AppDesign.spaceMd),
    child: ConsoleSections(
      children: [
        Padding(
          padding: AppDesign.panelPadding,
          child: PluginWarning(title: title, text: text, action: action),
        ),
      ],
    ),
  );
}

/// What a [PluginNote] says, inside a group.
class PluginWarning extends StatelessWidget {
  final String title;
  final String text;
  final Widget? action;
  const PluginWarning({
    super.key,
    required this.title,
    required this.text,
    this.action,
  });

  @override
  Widget build(BuildContext context) => Row(
    spacing: AppDesign.spaceMd,
    children: [
      Icon(
        Icons.warning_amber_outlined,
        size: AppDesign.iconSize,
        color: consoleTextColor(context, ConsoleTextTone.warning),
      ),
      Expanded(
        child: Semantics(
          liveRegion: true,
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              ConsoleText(
                title,
                role: ConsoleTextRole.controlLabel,
                tone: ConsoleTextTone.warning,
                weight: FontWeight.w600,
              ),
              ConsoleText(
                text,
                role: ConsoleTextRole.body,
                maxLines: 4,
                overflow: TextOverflow.ellipsis,
              ),
            ],
          ),
        ),
      ),
      ?action,
    ],
  );
}

/// One surface that fills its place: a name, a list or what stands for it,
/// and the keys for it.
class PluginSurface extends StatelessWidget {
  final String? title;
  final String? note;

  /// A switch at the right of the name.
  final Widget? end;

  /// Between the name and the list, such as a search.
  final Widget? head;
  final Widget? foot;
  final Widget child;
  const PluginSurface({
    super.key,
    this.title,
    this.note,
    this.end,
    this.head,
    this.foot,
    required this.child,
  });

  @override
  Widget build(BuildContext context) => ConsoleSections(
    children: [
      if (title case final title?)
        Padding(
          padding: end == null
              ? AppDesign.panelPadding
              : AppDesign.panelPadding.copyWith(
                  top: AppDesign.spaceXs,
                  bottom: AppDesign.spaceXs,
                ),
          child: ConsoleGroupTitle(title, note: note, end: end),
        ),
      if (head case final head?)
        Padding(padding: AppDesign.panelPadding, child: head),
      Expanded(child: child),
      if (foot case final foot?)
        Padding(padding: AppDesign.panelPadding, child: foot),
    ],
  );
}

/// The rows of a [PluginSurface], with a hairline between them. Only those in
/// sight are built.
class PluginList extends StatelessWidget {
  final int count;
  final IndexedWidgetBuilder row;
  const PluginList({super.key, required this.count, required this.row});

  @override
  Widget build(BuildContext context) => ConsoleMoreBelow(
    surface: ConsolePalette.of(context).well,
    child: ListView.separated(
      itemCount: count,
      itemBuilder: row,
      separatorBuilder: (_, _) => const ConsoleSectionLine(),
    ),
  );
}

class PluginSearch extends StatefulWidget {
  final String label;
  final ValueChanged<String> onChanged;
  const PluginSearch({super.key, required this.label, required this.onChanged});

  @override
  State<PluginSearch> createState() => _PluginSearchState();
}

class _PluginSearchState extends State<PluginSearch> {
  final _text = TextEditingController();

  @override
  void dispose() {
    _text.dispose();
    super.dispose();
  }

  void _changed() {
    setState(() {});
    widget.onChanged(_text.text.trim().toLowerCase());
  }

  @override
  Widget build(BuildContext context) => TextField(
    controller: _text,
    onChanged: (_) => _changed(),
    textInputAction: TextInputAction.search,
    decoration: InputDecoration(
      isDense: true,
      labelText: widget.label,
      prefixIcon: const Icon(Icons.search),
      suffixIcon: _text.text.isEmpty
          ? null
          : ConsoleIconButton(
              label: 'Clear search',
              onPressed: () {
                _text.clear();
                _changed();
              },
              child: const Icon(Icons.clear),
            ),
    ),
  );
}

/// One row of a plugin list.
class PluginRow extends StatelessWidget {
  final Widget child;
  final bool selected;
  final VoidCallback? onTap;
  const PluginRow({
    super.key,
    required this.child,
    this.selected = false,
    this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    return DecoratedBox(
      position: DecorationPosition.foreground,
      decoration: BoxDecoration(
        border: selected
            ? Border.all(color: p.selectedLine, width: p.selectedWidth)
            : null,
      ),
      child: InkWell(
        onTap: onTap,
        child: ConstrainedBox(
          constraints: const BoxConstraints(minHeight: AppDesign.controlHeight),
          child: Padding(
            padding: const EdgeInsets.symmetric(
              horizontal: AppDesign.spaceMd,
              vertical: AppDesign.spaceXs,
            ),
            child: child,
          ),
        ),
      ),
    );
  }
}

/// One step back or forward, named by the host. Fills the width it is given.
class PluginHistoryKey extends StatelessWidget {
  final PluginStore store;
  final bool forward;
  const PluginHistoryKey({
    super.key,
    required this.store,
    this.forward = false,
  });

  /// Both, side by side in the row of a panel or a group.
  static List<Widget> both(PluginStore store) => [
    PluginHistoryKey(store: store),
    PluginHistoryKey(store: store, forward: true),
  ];

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: store,
    builder: (context, _) {
      final word = forward ? 'Redo' : 'Undo';
      final step = forward ? store.rack.redo : store.rack.undo;
      return ConsoleKey(
        expand: true,
        label: step == null ? word : '$word: $step',
        icon: forward ? Icons.redo : Icons.undo,
        horizontalPadding: AppDesign.spaceSm,
        onPressed: step == null
            ? null
            : () => changePlugins(context, forward ? store.redo : store.undo),
        unavailableReason: 'Nothing to ${word.toLowerCase()}.',
      );
    },
  );
}

/// Shows [builder] while the plugins of [target] are loaded, and otherwise
/// what is in the way. Loads them once when it appears; it does not take them
/// back when something else, such as playback, has loaded others since.
class PluginScopeGate extends StatefulWidget {
  final PluginStore store;
  final PluginTarget target;
  final WidgetBuilder builder;
  const PluginScopeGate({
    super.key,
    required this.store,
    required this.target,
    required this.builder,
  });

  @override
  State<PluginScopeGate> createState() => _PluginScopeGateState();
}

class _PluginScopeGateState extends State<PluginScopeGate> {
  /// The one that is being loaded.
  PluginScope? _loading;
  String? _error;

  @override
  void initState() {
    super.initState();
    widget.store.watch(this, scope: widget.target.scope);
    _loading = widget.target.scope;
    _loadNext();
  }

  @override
  void didUpdateWidget(PluginScopeGate old) {
    super.didUpdateWidget(old);
    if (old.store != widget.store) old.store.unwatch(this);
    widget.store.watch(this, scope: widget.target.scope);
    if (old.target.scope != widget.target.scope) {
      _loading = widget.target.scope;
      _loadNext();
    }
  }

  @override
  void dispose() {
    widget.store.unwatch(this);
    super.dispose();
  }

  /// The store tells its listeners, which may not happen during a build.
  void _loadNext() =>
      WidgetsBinding.instance.addPostFrameCallback((_) => _load());

  Future<void> _load() async {
    if (!mounted) return;
    if (!widget.store.mayChange) {
      setState(() => _loading = null);
      return;
    }
    final scope = widget.target.scope;
    setState(() {
      _loading = scope;
      _error = null;
    });
    String? error;
    try {
      await widget.store.open(scope);
    } on PluginFailure catch (failure) {
      error = failure.message;
    }
    if (!mounted || widget.target.scope != scope) return;
    setState(() {
      _loading = null;
      _error = error;
    });
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: widget.store,
    builder: (context, _) {
      final store = widget.store;
      if (!store.rack.available) {
        return ConsoleStatus(
          label: 'Plugins are not available',
          detail: store.problem,
          icon: Icons.extension_off_outlined,
          framed: false,
        );
      }
      final there = store.rack.scope == widget.target.scope;
      if (_loading != null && !there) {
        return const ConsoleStatus(
          label: 'Loading plugins',
          icon: Icons.extension_outlined,
          loading: true,
          framed: false,
        );
      }
      if (!there) {
        return ConsoleStatus(
          label: 'Plugins are not loaded',
          detail: _error ?? 'The plugins of something else were loaded since.',
          icon: Icons.extension_outlined,
          framed: false,
          action: !store.mayChange
              ? null
              : ConsoleKey(label: 'Load plugins', onPressed: _load),
        );
      }
      final problem = store.problem ?? store.rack.problem;
      return Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          ConsoleBusyBar(busy: store.busy),
          if (problem != null)
            PluginNote(title: 'Check the plugins', text: problem),
          Expanded(child: Builder(builder: widget.builder)),
        ],
      );
    },
  );
}
