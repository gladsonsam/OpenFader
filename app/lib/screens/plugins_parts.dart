import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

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

String milliseconds(double ms) =>
    '${ms < 10 ? ms.toStringAsFixed(1) : ms.round()} ms';

/// What needs attention on a channel, in a word or two. Null when all is well.
String? pluginMark(PluginChain chain) {
  final missing = chain.slots.where((slot) => slot.missing).length;
  if (chain.state == PluginChainState.replaced) return 'Stopped';
  if (missing > 0) {
    return missing == 1 ? 'Not installed' : '$missing not installed';
  }
  if (chain.state == PluginChainState.starting && chain.error != null) {
    return 'Waiting';
  }
  return chain.troubled ? 'Has a problem' : null;
}

/// A line under a name for what is so now or what is wrong. Its place is
/// always kept, so nothing below it moves.
class PluginNote extends StatelessWidget {
  final String? detail;

  /// Takes the place of [detail]. A tap shows all of a long one.
  final String? warning;
  const PluginNote({super.key, this.detail, this.warning});

  @override
  Widget build(BuildContext context) => ConsoleStatusLine(
    warning ?? detail,
    role: ConsoleTextRole.smallLabel,
    tone: warning == null ? ConsoleTextTone.muted : ConsoleTextTone.warning,
  );
}

/// The frame of every plugin window: what is in it, and [keys] at its foot.
/// Always of one size, so searching moves nothing.
class PluginDialog extends StatelessWidget {
  final String title;

  /// The line under [title]. Its place is kept when it is empty.
  final Widget? note;
  final bool busy;
  final Widget child;

  /// Beside the title, before the one that closes the window.
  final List<Widget> icons;
  final List<Widget> keys;
  const PluginDialog({
    super.key,
    required this.title,
    required this.child,
    this.note,
    this.busy = false,
    this.icons = const [],
    this.keys = const [],
  });

  static const _width = 720.0, _height = 640.0;

  @override
  Widget build(BuildContext context) => ConsoleToolPanel(
    title: title,
    header: Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Semantics(
          header: true,
          child: ConsoleText(
            title,
            role: ConsoleTextRole.sectionTitle,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
          ),
        ),
        ?note,
      ],
    ),
    end: Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        ...icons,
        ConsoleIconButton(
          label: 'Close',
          onPressed: () => Navigator.pop(context),
          child: const Icon(Icons.close),
        ),
      ],
    ),
    busy: busy,
    maxWidth: _width,
    height: _height,
    leastHeight: AppDesign.touchTarget * 7,
    keys: keys,
    children: [Expanded(child: child)],
  );
}

/// A name with a line of facts under it. Large text takes a second line before
/// it is cut off, but not in a row of a [fixed] height.
class PluginTitle extends StatelessWidget {
  final String title;
  final String? detail;
  final ConsoleTextRole role;
  final ConsoleTextTone tone;
  final bool fixed;
  const PluginTitle({
    super.key,
    required this.title,
    this.detail,
    this.role = ConsoleTextRole.sectionTitle,
    this.tone = ConsoleTextTone.muted,
    this.fixed = false,
  });

  @override
  Widget build(BuildContext context) {
    final lines = !fixed && consoleLargeText(context) ? 2 : 1;
    return Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        ConsoleText(
          title,
          role: role,
          maxLines: lines,
          overflow: TextOverflow.ellipsis,
          shrinks: false,
        ),
        if (detail case final detail?)
          ConsoleText(
            detail,
            role: ConsoleTextRole.smallLabel,
            tone: tone,
            maxLines: lines,
            overflow: TextOverflow.ellipsis,
            shrinks: false,
          ),
      ],
    );
  }
}

/// A name and, at the right end of its row, what belongs to it. The name gets
/// the room first, except beside a [value] that has to be read [whole].
class PluginNameLine extends StatelessWidget {
  final String name, value;
  final FontWeight? weight;
  final ConsoleTextRole valueRole;
  final ConsoleTextTone valueTone;
  final bool whole;

  /// Before the [value].
  final Icon? mark;
  const PluginNameLine({
    super.key,
    required this.name,
    this.value = '',
    this.weight,
    this.valueRole = ConsoleTextRole.body,
    this.valueTone = ConsoleTextTone.muted,
    this.whole = false,
    this.mark,
  });

  /// Of the row, for a name beside a value that can be cut off.
  static const _most = .7;

  @override
  Widget build(BuildContext context) {
    final title = ConsoleText(
      name,
      weight: weight,
      maxLines: 1,
      overflow: TextOverflow.ellipsis,
      shrinks: false,
    );
    if (value.isEmpty) return title;
    final end = Row(
      mainAxisSize: MainAxisSize.min,
      spacing: AppDesign.spaceSm,
      children: [
        ?mark,
        Flexible(
          child: ConsoleText(
            value,
            role: valueRole,
            tone: valueTone,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            // Only where the whole row is too short for it.
            shrinks: whole,
          ),
        ),
      ],
    );
    return LayoutBuilder(
      builder: (context, box) => Row(
        children: whole
            ? [
                Expanded(child: title),
                const SizedBox(width: AppDesign.spaceSm),
                ConstrainedBox(
                  constraints: BoxConstraints(
                    maxWidth: math.max(0, box.maxWidth - AppDesign.spaceSm),
                  ),
                  child: end,
                ),
              ]
            : [
                ConstrainedBox(
                  constraints: BoxConstraints(maxWidth: box.maxWidth * _most),
                  child: title,
                ),
                const SizedBox(width: AppDesign.spaceSm),
                Expanded(
                  child: Align(alignment: Alignment.centerRight, child: end),
                ),
              ],
      ),
    );
  }
}

/// The rows of a list, with a hairline between them. Only those in sight are
/// built.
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

  /// Enter was pressed.
  final VoidCallback? onSubmitted;
  final bool autofocus;
  const PluginSearch({
    super.key,
    required this.label,
    required this.onChanged,
    this.onSubmitted,
    this.autofocus = false,
  });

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
    autofocus: widget.autofocus,
    // Goes on with the next search when nothing was chosen.
    onEditingComplete: widget.onSubmitted ?? () {},
    textInputAction: TextInputAction.search,
    decoration: InputDecoration(
      isDense: true,
      hintText: widget.label,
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

/// One row of a plugin list. Its choices open with a secondary click, or when
/// it is held.
class PluginRow extends StatelessWidget {
  final Widget child;
  final bool selected;
  final VoidCallback? onTap;

  /// Read each time the menu opens.
  final List<ConsoleMoreAction> Function()? menu;
  final EdgeInsets padding;
  const PluginRow({
    super.key,
    required this.child,
    this.selected = false,
    this.onTap,
    this.menu,
    this.padding = const EdgeInsets.symmetric(horizontal: AppDesign.spaceMd),
  });

  static double heightOf(BuildContext context) =>
      ConsoleSectionRow.heightOf(context);

  void _open(BuildContext context, [Offset? at]) {
    final actions = menu?.call() ?? const <ConsoleMoreAction>[];
    if (actions.isNotEmpty) showConsoleMore(context, actions, at: at);
  }

  @override
  Widget build(BuildContext context) {
    final body = Material(
      color: selected
          ? ConsolePalette.of(context).selected
          : Colors.transparent,
      child: InkWell(
        onTap: onTap,
        onLongPress: menu == null ? null : () => _open(context),
        child: ConstrainedBox(
          constraints: BoxConstraints(minHeight: heightOf(context)),
          child: Padding(padding: padding, child: child),
        ),
      ),
    );
    return menu == null
        ? body
        : ConsoleMenuArea(
            onMenu: (context, at, _) => _open(context, at),
            child: body,
          );
  }
}

/// One step back or forward.
class PluginHistoryKey extends StatelessWidget {
  final PluginStore store;
  final bool forward;
  const PluginHistoryKey({
    super.key,
    required this.store,
    this.forward = false,
  });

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
      return ConsoleIconButton(
        // Named by the host.
        label: step == null ? word : '$word: $step',
        onPressed: step == null
            ? null
            : () => changePlugins(context, forward ? store.redo : store.undo),
        child: Icon(forward ? Icons.redo : Icons.undo),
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
  PluginFailure? _error;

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
    final scope = widget.target.scope;
    setState(() {
      _loading = scope;
      _error = null;
    });
    PluginFailure? error;
    try {
      await widget.store.open(scope);
    } on PluginFailure catch (failure) {
      error = failure;
    }
    if (!mounted || widget.target.scope != scope) return;
    setState(() {
      _loading = null;
      _error = error;
    });
  }

  Future<void> _stopInserts() async {
    if (await changePlugins(context, widget.store.inserts.allOff)) {
      await _load();
    }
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
        final error = _error;
        return ConsoleStatus(
          label: error is InsertsInTheWay
              ? 'Live inserts are on'
              : 'Plugins are not loaded',
          detail: error?.message ?? 'Other plugins are loaded now.',
          icon: Icons.extension_outlined,
          framed: false,
          action: error is InsertsInTheWay
              ? ConsoleKey(
                  label: 'Stop inserts',
                  tone: ConsoleKeyTone.danger,
                  on: true,
                  onPressed: _stopInserts,
                )
              : ConsoleKey(label: 'Load plugins', onPressed: _load),
        );
      }
      return Stack(
        fit: StackFit.expand,
        children: [
          Builder(builder: widget.builder),
          Positioned(
            top: 0,
            left: 0,
            right: 0,
            child: ConsoleBusyBar(busy: store.busy),
          ),
        ],
      );
    },
  );
}
