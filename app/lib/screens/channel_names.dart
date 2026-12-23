import 'dart:async';
import 'dart:convert';

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../core/channel_name.dart';
import '../ui/console.dart';
import '../widgets/channel_name_editor.dart';
import '../widgets/channel_symbol.dart';

/// The names, colors and icons of all strips, to go through one after another.
class ChannelNamesPage extends StatefulWidget {
  final ChannelNameStore store;

  /// By kind, in the order of the mixer.
  final List<NamedStrips> Function() groups;
  const ChannelNamesPage({
    super.key,
    required this.store,
    required this.groups,
  });

  @override
  State<ChannelNamesPage> createState() => _ChannelNamesPageState();
}

class _ChannelNamesPageState extends State<ChannelNamesPage> {
  final _names = <int, FocusNode>{};

  FocusNode _nameOf(int channel) => _names.putIfAbsent(channel, FocusNode.new);

  @override
  void dispose() {
    for (final node in _names.values) {
      node.dispose();
    }
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: widget.store,
    builder: (context, _) {
      final store = widget.store;
      final groups = widget.groups();
      final order = [
        for (final group in groups)
          for (final strip in group.strips) strip.channel,
      ];
      final targets = {
        for (final channel in order) channel: ?store.captureNameTarget(channel),
      };
      final colors = targets.values.any(
        (target) =>
            store.canChange(target, 'color') &&
            store.colorsForChannel(target).isNotEmpty,
      );
      final icons = targets.values.any(
        (target) => store.canChange(target, 'icon'),
      );
      void next(int channel) {
        final at = order.indexOf(channel) + 1;
        if (at > 0 && at < order.length) {
          _nameOf(order[at]).requestFocus();
        } else {
          FocusScope.of(context).unfocus();
        }
      }

      // The console keeps its size, so the list makes room for the keyboard.
      return Padding(
        padding: EdgeInsets.only(
          bottom: MediaQuery.viewInsetsOf(context).bottom,
        ),
        child: CustomScrollView(
          slivers: [
            for (final group in groups) ...[
              SliverPadding(
                padding: const EdgeInsets.fromLTRB(
                  AppDesign.spaceMd,
                  AppDesign.spaceMd,
                  AppDesign.spaceMd,
                  AppDesign.spaceXs,
                ),
                sliver: SliverToBoxAdapter(
                  child: ConsoleText(
                    group.title,
                    role: ConsoleTextRole.sectionTitle,
                  ),
                ),
              ),
              SliverPadding(
                padding: const EdgeInsets.symmetric(
                  horizontal: AppDesign.spaceSm,
                ),
                sliver: SliverGrid.builder(
                  gridDelegate: const SliverGridDelegateWithMaxCrossAxisExtent(
                    maxCrossAxisExtent: 480,
                    mainAxisExtent: AppDesign.touchTarget + AppDesign.spaceSm,
                    crossAxisSpacing: AppDesign.spaceLg,
                  ),
                  itemCount: group.strips.length,
                  itemBuilder: (context, index) {
                    final strip = group.strips[index];
                    final target = targets[strip.channel];
                    if (target == null) return const SizedBox();
                    return _Row(
                      key: ValueKey((target.session, target.key)),
                      store: store,
                      strip: strip,
                      target: target,
                      colors: colors,
                      icons: icons,
                      focus: _nameOf(strip.channel),
                      onNext: () => next(strip.channel),
                      last: strip.channel == order.last,
                    );
                  },
                ),
              ),
            ],
            const SliverToBoxAdapter(
              child: SizedBox(height: AppDesign.spaceMd),
            ),
          ],
        ),
      );
    },
  );
}

class _Row extends StatefulWidget {
  final ChannelNameStore store;
  final NamedStrip strip;
  final ChannelNameTarget target;

  /// Whether any strip has a color or an icon to choose. The room is then
  /// kept in every row.
  final bool colors, icons, last;
  final FocusNode focus;
  final VoidCallback onNext;
  const _Row({
    super.key,
    required this.store,
    required this.strip,
    required this.target,
    required this.colors,
    required this.icons,
    required this.last,
    required this.focus,
    required this.onNext,
  });

  @override
  State<_Row> createState() => _RowState();
}

class _RowState extends State<_Row> {
  late final _text = TextEditingController(text: widget.target.name);

  /// The strip as it was when its name was tapped.
  ChannelNameTarget? _editing;

  @override
  void initState() {
    super.initState();
    widget.focus.addListener(_focusChanged);
  }

  @override
  void didUpdateWidget(_Row old) {
    super.didUpdateWidget(old);
    if (old.focus != widget.focus) {
      old.focus.removeListener(_focusChanged);
      widget.focus.addListener(_focusChanged);
    }
    if (_editing == null) _showCurrent();
  }

  @override
  void dispose() {
    widget.focus.removeListener(_focusChanged);
    // Leaving the page is no reason to lose a name.
    unawaited(_save(quiet: true));
    _text.dispose();
    super.dispose();
  }

  void _showCurrent() {
    final name = widget.target.name ?? '';
    if (_text.text != name) _text.text = name;
  }

  void _say(String message) => showConsoleNotice(
    context,
    ConsoleNotice(
      '${widget.strip.number}: $message',
      icon: Icons.block,
      problem: true,
    ),
  );

  void _focusChanged() {
    if (!widget.focus.hasFocus) {
      unawaited(_save());
    } else if (_editing == null &&
        widget.store.nameEditError(widget.target) == null) {
      _editing = widget.target;
      _text.selection = TextSelection(
        baseOffset: 0,
        extentOffset: _text.text.length,
      );
    }
  }

  Future<void> _save({bool quiet = false}) async {
    final target = _editing;
    _editing = null;
    if (target == null || _text.text == target.name) return;
    final followed = widget.store.followsSourceName(target) == true;
    final error = await widget.store.renameChannel(target, _text.text);
    if (quiet || !mounted) return;
    if (error == null) {
      if (followed) showSourceNameEnded(context, widget.store, target);
      return;
    }
    if (_editing == null) _showCurrent();
    _say(error);
  }

  @override
  Widget build(BuildContext context) {
    final p = ConsolePalette.of(context);
    final store = widget.store;
    final target = widget.target;
    final number = widget.strip.number;
    final nameError = store.nameEditError(target);
    final iconError = store.iconEditError(target);
    final choices = store.canChange(target, 'color')
        ? store.colorsForChannel(target)
        : const <ChannelColorChoice>[];
    final colorError = store.colorEditError(target);
    final color = choices
        .where((c) => c.value == store.colorForChannel(target))
        .firstOrNull;
    final limit = store.nameByteLimit;
    Widget key(
      String label,
      String? error,
      void Function(BuildContext) open,
      Widget child,
    ) => Builder(
      builder: (context) => ConsoleIconButton(
        label: ['$label of $number', ?error].join('. '),
        filled: true,
        onPressed: () => error == null ? open(context) : _say(error),
        child: Opacity(opacity: error == null ? 1 : .4, child: child),
      ),
    );
    return Row(
      children: [
        SizedBox(
          width: AppDesign.touchTarget + AppDesign.spaceXl,
          child: ConsoleText(
            number,
            role: ConsoleTextRole.smallLabel,
            tone: ConsoleTextTone.muted,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            textAlign: TextAlign.center,
          ),
        ),
        if (widget.icons) ...[
          if (!store.canChange(target, 'icon'))
            const SizedBox.square(dimension: AppDesign.touchTarget)
          else
            key(
              'Icon',
              iconError,
              (context) =>
                  showChannelNameEditor(context, store, target, icons: true),
              SizedBox.square(
                dimension: AppDesign.space2xl,
                child: ChannelIconArtwork(store.resolveChannelIcon(target)),
              ),
            ),
          const SizedBox(width: AppDesign.spaceXs),
        ],
        if (widget.colors) ...[
          if (choices.isEmpty)
            // Keeps the names in one column.
            const SizedBox.square(dimension: AppDesign.touchTarget)
          else
            key(
              'Color',
              colorError,
              (context) =>
                  showChannelNameEditor(context, store, target, colors: true),
              color == null
                  ? Icon(Icons.palette_outlined, color: p.mutedText)
                  : ChannelColorChip(color, size: AppDesign.space2xl),
            ),
          const SizedBox(width: AppDesign.spaceXs),
        ],
        if (!store.canChange(target, 'name'))
          Expanded(
            child: Padding(
              padding: const EdgeInsets.symmetric(
                horizontal: AppDesign.spaceMd,
              ),
              child: ConsoleText(
                widget.strip.name,
                role: ConsoleTextRole.sectionTitle,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
              ),
            ),
          )
        else
          Expanded(
            child: TextField(
              controller: _text,
              focusNode: widget.focus,
              readOnly: nameError != null,
              onTap: nameError == null ? null : () => _say(nameError),
              autocorrect: false,
              enableSuggestions: false,
              textInputAction: widget.last
                  ? TextInputAction.done
                  : TextInputAction.next,
              onEditingComplete: widget.onNext,
              onTapOutside: (_) => widget.focus.unfocus(),
              inputFormatters: [
                if (limit != null)
                  TextInputFormatter.withFunction(
                    (old, now) =>
                        utf8.encode(now.text).length <= limit ? now : old,
                  ),
              ],
              style: AppDesign.type(
                AppDesign.sectionTitle,
                color: nameError == null ? p.text : p.mutedText,
              ),
              decoration: InputDecoration(
                isDense: true,
                hintText: widget.strip.name,
                semanticCounterText: 'Name of $number',
              ),
            ),
          ),
      ],
    );
  }
}
