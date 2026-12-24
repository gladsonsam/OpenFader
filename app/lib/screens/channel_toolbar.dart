// Channel toolbar: home returns to the mixer with state retained.
library;

import 'package:material_ui/material_ui.dart';
import '../widgets/channel_symbol.dart';

import '../ui/console.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter_svg/flutter_svg.dart';
import '../u4law.dart';
import '../widgets/channel_name_editor.dart';
import 'channel.dart';

enum ChannelTool { fx, settings, routing, layout, scenes }

class ChannelToolbar extends StatelessWidget {
  final ChannelStore store;
  final bool compact;
  final bool embedded;

  /// The value under its name, for the sidebar.
  final bool stacked;
  final Widget? trailing;
  final VoidCallback onHome;
  final ValueChanged<ChannelTool> onTool;
  final VoidCallback? onLock;
  final ValueListenable<ChannelFocus?>? controlFocus;

  /// The level of the strip beside the page, where a mix is open and that is
  /// not the fader of the channel.
  final ChannelFocus? sendFocus;

  /// Opens the names of all channels, where they can be changed.
  final VoidCallback? onAllNames;

  const ChannelToolbar(
      {super.key,
      required this.store,
      required this.compact,
      required this.onHome,
      required this.onTool,
      this.onLock,
      this.onAllNames,
      this.controlFocus,
      this.sendFocus,
      this.embedded = false,
      this.stacked = false,
      this.trailing});

  @override
  Widget build(BuildContext context) {
    if (controlFocus != null) {
      return ValueListenableBuilder<ChannelFocus?>(
          valueListenable: controlFocus!,
          builder: (context, focus, _) => _toolbar(context, focus));
    }
    return _toolbar(context, null);
  }

  Widget _toolbar(BuildContext context, ChannelFocus? used) {
    final focus = used ?? sendFocus;
    return Container(
      height: stacked
          ? null
          : embedded
          ? 52
          : compact
              ? 64
              : 68,
      decoration: embedded
          ? null
          : BoxDecoration(
              color: ConsolePalette.of(context).page,
              border: Border(
                  bottom: BorderSide(
                      color: ConsolePalette.of(context).lineHeader))),
      child: LayoutBuilder(builder: (context, box) {
        final toolsWidth = compact ? 44.0 : 296.0;
        final toolsLeft = box.maxWidth - 16 - toolsWidth;
        final readoutWidth =
            compact ? box.maxWidth - 152 : (toolsLeft - 60) * .63;
        final palette = ConsolePalette.of(context);
        final labelStyle =
            AppDesign.type(compact ? 12 : 14, color: palette.mutedText);
        // On a phone a small line over a name, as in the bar of the mixer.
        final (overStyle, captionStyle) = compact && !stacked
            ? (
                AppDesign.type(AppDesign.minorText, color: palette.mutedText)
                    .copyWith(height: 1),
                AppDesign.type(AppDesign.body,
                    color: palette.text, weight: palette.weight(FontWeight.w600)),
              )
            : (labelStyle, labelStyle);
        final target = store.captureNameTarget();
        final identity = store.stripKey == 'main'
            ? 'Main LR'
            : target?.label ?? 'Channel ${store.channelNumber}';
        final named = store.stripKey != 'main' &&
            (target?.name?.trim().isNotEmpty ?? false);
        final title = named ? '$identity, ${store.displayName}' : identity;
        final shortId = target?.compactLabel;
        final heading = !compact || !named
            ? title
            : shortId == null
                ? store.displayName
                : '$shortId, ${store.displayName}';
        // The whole name where there is room for it.
        final (caption, shortCaption) = focus == null
            ? ('Fader', 'Fader')
            : (
                focus.fullLabel ?? '${focus.title}, ${focus.label}',
                focus.compactLabel ?? focus.label,
              );
        void rename() {
          final current = store.captureNameTarget();
          if (current != null &&
              current.session == target?.session &&
              current.key == target?.key &&
              current.accessEpoch == target?.accessEpoch) {
            showChannelNameEditor(context, store, current,
                onAllNames: onAllNames);
          }
        }
        final renameAction = target == null ? null : rename;
        final description = target == null ? title : 'Rename $title';
        final name = Semantics(
            button: renameAction != null,
            excludeSemantics: true,
            label: description,
            onTap: renameAction,
            child: InkWell(
                onTap: renameAction,
                child: SizedBox(
                    // Two lines of the largest text need all of the bar.
                    height: embedded
                        ? AppDesign.readoutHeight
                        : AppDesign.touchTarget,
                    child: Column(
                        mainAxisAlignment:
                            MainAxisAlignment.center,
                        crossAxisAlignment: stacked
                            ? CrossAxisAlignment.center
                            : CrossAxisAlignment.start,
                        spacing: compact && !stacked ? AppDesign.spaceXs / 2 : 0,
                        children: [
                          ConsoleShrink(child: Text(
                              heading,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: overStyle)),
                          LayoutBuilder(
                              builder: (context, room) => ConsoleShrink(child: Text(
                                  consoleTextFits(
                                          context,
                                          caption,
                                          captionStyle,
                                          room.maxWidth)
                                      ? caption
                                      : shortCaption,
                                  maxLines: 1,
                                  overflow:
                                      TextOverflow.ellipsis,
                                  style: captionStyle))),
                        ]))));
        final sends = used == null;
        Widget value(Alignment alignment) => focus == null
            ? _FaderValue(
                key: ValueKey((store.stripKey, store.connectionEpoch)),
                store: store,
                compact: compact,
                alignment: alignment)
            : _FocusedValue(
                focus: focus,
                compact: compact,
                alignment: alignment,
                allowNegativeInfinity: sends,
                isCurrent: () =>
                    sends || identical(controlFocus?.value, focus));
        if (stacked) {
          return Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Expanded(child: name),
                Expanded(child: value(Alignment.center)),
              ]);
        }
        final readout = Container(
            padding: embedded
                ? EdgeInsets.zero
                : const EdgeInsets.symmetric(horizontal: 12),
            decoration: embedded
                ? null
                : BoxDecoration(
                    color: palette.panel,
                    borderRadius: AppDesign.radius,
                    border: Border.all(color: palette.linePanel)),
            child: Stack(alignment: Alignment.center, children: [
              if (trailing != null && !compact)
                Align(
                    alignment: Alignment.centerRight,
                    child: FractionallySizedBox(
                        widthFactor: .30, child: trailing)),
              Align(
                  alignment: Alignment.centerLeft,
                  child: FractionallySizedBox(
                      widthFactor: compact ? .45 : .30,
                      child: name)),
              Align(
                  alignment: compact ? Alignment.centerRight : Alignment.center,
                  child: FractionallySizedBox(
                      widthFactor: compact ? .50 : .40,
                      child: value(compact
                          ? Alignment.centerRight
                          : Alignment.center))),
            ]));
        if (embedded) return readout;
        return Stack(alignment: Alignment.centerLeft, children: [
          Positioned(left: 16, child: _HomeButton(onHome: onHome)),
          Positioned(
              left: compact ? 76 : 60 + (toolsLeft - 60 - readoutWidth) / 2,
              width: readoutWidth,
              height: 52,
              child: readout),
          Positioned(
              left: toolsLeft,
              child: Row(children: [
                if (!compact) ...[
                  _ToolButton(
                      label: 'Effects',
                      onPressed: () => onTool(ChannelTool.fx),
                      child: const EffectsIcon()),
                  const SizedBox(width: AppDesign.spaceSm),
                  _ToolButton(
                      label: 'Settings',
                      onPressed: () => onTool(ChannelTool.settings),
                      child: const DesignIcon(DesignSymbol.settings)),
                  const SizedBox(width: AppDesign.spaceSm),
                  _ToolButton(
                      label: 'Routing',
                      onPressed: () => onTool(ChannelTool.routing),
                      child: const DesignIcon(DesignSymbol.routing)),
                  const SizedBox(width: AppDesign.spaceSm),
                  _ToolButton(
                      label: 'Layout',
                      onPressed: () => onTool(ChannelTool.layout),
                      child: const DesignIcon(DesignSymbol.layout)),
                  const SizedBox(width: AppDesign.spaceSm),
                  SizedBox(
                      width: 88,
                      height: 44,
                      child: ConsoleButton(
                          onPressed: () => onTool(ChannelTool.scenes),
                          size: ConsoleButtonSize.large,
                          label: 'Shows')),
                ] else
                  _ChannelMenuButton(onSelected: (action) => action(), items: [
                    for (final t in ChannelTool.values)
                      PopupMenuItem(
                          value: () => onTool(t),
                          child:
                              Text(_toolLabel(t), style: AppDesign.type(AppDesign.controlLabel))),
                    if (store.lockAction case final action? when onLock != null)
                      PopupMenuItem(
                          value: onLock!,
                          child: Text(
                              action,
                              style: AppDesign.type(AppDesign.controlLabel))),
                  ]),
              ])),
        ]);
      }));
  }
}

class _FocusedValue extends StatefulWidget {
  final ChannelFocus focus;
  final bool compact;
  final bool Function() isCurrent;
  final bool allowNegativeInfinity;
  final Alignment alignment;
  const _FocusedValue(
      {required this.focus,
      required this.compact,
      required this.isCurrent,
      required this.alignment,
      this.allowNegativeInfinity = false});

  @override
  State<_FocusedValue> createState() => _FocusedValueState();
}

class _FocusedValueState extends State<_FocusedValue> {
  final _controller = TextEditingController();
  final _inputFocus = FocusNode();
  bool _editing = false;
  Object? _entry;
  bool _refused = false;
  String _shown = '';

  bool get _currentEntry =>
      _editing &&
      widget.isCurrent() &&
      widget.focus.enabled &&
      _entry == widget.focus.editIdentity?.call();

  @override
  void initState() {
    super.initState();
    widget.focus.valueListenable?.addListener(_refresh);
    _open();
  }

  void _open() {
    if (!widget.focus.typing) return;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted && !_editing) _start();
    });
  }

  void _refresh() {
    if (_editing && !_currentEntry) {
      _editing = false;
      _refused = false;
      _inputFocus.unfocus();
    }
    setState(() {});
  }

  @override
  void didUpdateWidget(covariant _FocusedValue oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (!identical(oldWidget.focus, widget.focus)) {
      oldWidget.focus.valueListenable?.removeListener(_refresh);
      widget.focus.valueListenable?.addListener(_refresh);
      _editing = false;
      _refused = false;
      _inputFocus.unfocus();
      _open();
    }
  }

  @override
  void dispose() {
    widget.focus.valueListenable?.removeListener(_refresh);
    _controller.dispose();
    _inputFocus.dispose();
    super.dispose();
  }

  void _start() {
    if (!widget.focus.enabled || !widget.isCurrent()) return;
    _entry = widget.focus.editIdentity?.call();
    _controller.text = _shown =
        widget.focus.entryText?.call() ?? widget.focus.text();
    _controller.selection =
        TextSelection(baseOffset: 0, extentOffset: _controller.text.length);
    setState(() {
      _editing = true;
      _refused = false;
    });
    _inputFocus.requestFocus();
  }

  /// Told as a notice, as a line under the number has no room in the bar.
  void _refuse(String reason) {
    setState(() => _refused = true);
    showConsoleFeedback(context, reason, problem: true);
  }

  void _submit() {
    final focus = widget.focus;
    if (!_currentEntry) {
      setState(() => _editing = false);
      return;
    }
    // What is only confirmed stays as it is, also what the text rounds off.
    if (_controller.text == _shown) {
      setState(() {
        _editing = false;
        _refused = false;
      });
      _inputFocus.unfocus();
      return;
    }
    var input = _controller.text.trim().toLowerCase()
        .replaceAll(',', '.').replaceAll('−', '-');
    final frequency = focus.label == 'Frequency';
    final kilo = frequency && (input.endsWith('k') || input.endsWith('khz'));
    if (frequency) input = input.replaceFirst(RegExp(r'\s*(khz|hz|k)$'), '');
    final silent = const ['-inf', '-infinity', '-∞'].contains(input.trim());
    final silence = focus.silence;
    final negativeInfinity =
        silent && silence == null && widget.allowNegativeInfinity;
    final parsed = silent && silence != null
        ? silence
        : negativeInfinity
        ? double.negativeInfinity
        : double.tryParse(input.trim());
    var value = parsed == null ? null : parsed * (kilo ? 1000 : 1);
    if (focus.resolveChoice case final resolve?) {
      value = value == null ? null : resolve(value);
      if (value == null) {
        _refuse(focus.choiceError);
        return;
      }
    }
    if (value == null ||
        (!negativeInfinity &&
            (!value.isFinite || value < focus.min || value > focus.max))) {
      String bound(double v) => v != 0 && v.abs() < .1
          ? double.parse(v.toStringAsPrecision(3)).toString()
          : v.toStringAsFixed(1);
      _refuse('Range ${bound(focus.min)}–${bound(focus.max)}');
      return;
    }
    focus.apply(value);
    if (mounted) {
      setState(() {
        _editing = false;
        _refused = false;
      });
    }
    _inputFocus.unfocus();
  }

  @override
  Widget build(BuildContext context) {
    final focus = widget.focus;
    final style = AppDesign.type(
        widget.compact
            ? AppDesign.compactParameterValue
            : AppDesign.parameterValue,
        color: ConsolePalette.of(context).accent,
        weight: FontWeight.w700);
    if (_currentEntry) {
      return TextField(
        controller: _controller,
        focusNode: _inputFocus,
        keyboardType:
            const TextInputType.numberWithOptions(signed: true, decimal: true),
        textInputAction: TextInputAction.done,
        textAlign: switch (widget.alignment.x) {
          < 0 => TextAlign.start,
          > 0 => TextAlign.end,
          _ => TextAlign.center,
        },
        style: _refused
            ? style.copyWith(
                color: ConsolePalette.of(context).readable(
                    ConsolePalette.of(context).mute))
            : style,
        decoration: InputDecoration(
          isDense: true,
          contentPadding:
              const EdgeInsets.symmetric(horizontal: 4, vertical: 8),
          suffixText: focus.label == 'Frequency' ? 'Hz' : null,
        ),
        onChanged: (_) {
          if (_refused) setState(() => _refused = false);
        },
        onSubmitted: (_) => _submit(),
        onTapOutside: (_) {
          setState(() {
            _editing = false;
            _refused = false;
          });
          _inputFocus.unfocus();
        },
      );
    }
    final enabled = focus.enabled && widget.isCurrent();
    final text = focus.text();
    return Semantics(
      button: enabled,
      excludeSemantics: true,
      label: '${focus.title} ${focus.label}, $text',
      hint: enabled ? 'Edit value' : null,
      onTap: enabled ? _start : null,
      child: InkWell(
        onTap: enabled ? _start : null,
        child: SizedBox(
            height: AppDesign.touchTarget,
            child: Align(
                alignment: widget.alignment,
                // Smaller rather than cut.
                child: FittedBox(
                    fit: BoxFit.scaleDown,
                    child: Text(text,
                        maxLines: 1, style: style.copyWith(height: 1))))),
      ),
    );
  }
}

class _ChannelMenuButton extends StatelessWidget {
  final ValueChanged<VoidCallback> onSelected;
  final List<PopupMenuEntry<VoidCallback>> items;
  const _ChannelMenuButton({required this.onSelected, required this.items});

  @override
  Widget build(BuildContext context) => _ToolButton(
      label: 'Menu',
      semanticTap: true,
      onPressed: () => _open(context),
      child: const DesignIcon(DesignSymbol.menu));

  Future<void> _open(BuildContext context) async {
    final box = context.findRenderObject() as RenderBox?;
    final overlay =
        Overlay.of(context).context.findRenderObject() as RenderBox?;
    if (box == null || overlay == null) return;
    final choice = await showMenu<VoidCallback>(
      popUpAnimationStyle: AnimationStyle.noAnimation,
      context: context,
      color: ConsolePalette.of(context).chip,
      position: RelativeRect.fromRect(
          Rect.fromPoints(
              box.localToGlobal(Offset.zero, ancestor: overlay),
              box.localToGlobal(box.size.bottomRight(Offset.zero),
                  ancestor: overlay)),
          Offset.zero & overlay.size),
      items: items,
    );
    if (choice != null) onSelected(choice);
  }
}

String _toolLabel(ChannelTool t) => switch (t) {
      ChannelTool.fx => 'Effects',
      ChannelTool.settings => 'Settings',
      ChannelTool.routing => 'Routing',
      ChannelTool.layout => 'Layout',
      ChannelTool.scenes => 'Shows',
    };

class _HomeButton extends StatelessWidget {
  final VoidCallback onHome;
  const _HomeButton({required this.onHome});

  @override
  Widget build(BuildContext context) => _ToolButton(
      label: 'Return to Mixer',
      semanticTap: true,
      onPressed: onHome,
      child: SvgPicture.string(
          '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="m3 10 9-7 9 7M5 9v11h5v-6h4v6h5V9"/></svg>',
          width: 22,
          height: 22,
          colorFilter: ColorFilter.mode(
              ConsolePalette.of(context).mutedText, BlendMode.srcIn)));
}

/// 44 px chip-styled button; [semanticTap] also exposes the tap action.
class _ToolButton extends StatelessWidget {
  final String label;
  final bool semanticTap;
  final Widget child;
  final VoidCallback onPressed;
  const _ToolButton(
      {required this.label,
      required this.child,
      required this.onPressed,
      this.semanticTap = false});

  @override
  Widget build(BuildContext context) => Semantics(
      button: true,
      label: label,
      onTap: semanticTap ? onPressed : null,
      child: SizedBox(
          width: 44,
          height: 44,
          child: InkWell(
              borderRadius: BorderRadius.circular(10),
              onTap: onPressed,
              child: Container(
                  alignment: Alignment.center,
                  decoration: BoxDecoration(
                      color: ConsolePalette.of(context).chip,
                      borderRadius: BorderRadius.circular(10),
                      border: Border.all(
                          color: ConsolePalette.of(context).linePanel)),
                  child: child))));
}

class _FaderValue extends StatefulWidget {
  final ChannelStore store;
  final bool compact;
  final Alignment alignment;
  const _FaderValue(
      {super.key,
      required this.store,
      required this.compact,
      required this.alignment});

  @override
  State<_FaderValue> createState() => _FaderValueState();
}

class _FaderValueState extends State<_FaderValue> {
  late final _target = widget.store.stripKey;
  late final _epoch = widget.store.connectionEpoch;
  bool _current() =>
      widget.store.stripKey == _target &&
      widget.store.connectionEpoch == _epoch;
  late final _focus = ChannelFocus(
      title: 'Channel fader',
      label: 'Level',
      text: () => '${fmtDb(widget.store.faderNote().value)} dB',
      entryText: () => fmtDb(widget.store.faderNote().value),
      valueListenable:
          Listenable.merge([widget.store, widget.store.faderNote()]),
      editIdentity: () => (
            widget.store.controlAccessEpoch,
            widget.store.channelFaderIdentity,
            widget.store.faderNote().value,
          ),
      min: 0,
      max: 1,
      resolveRange: () => _current() &&
              widget.store.channelFaderIdentity != null &&
              widget.store.faderNote().value.isFinite
          ? widget.store.faderEntryRange
          : null,
      apply: (value) {
        if (_current() && widget.store.channelFaderIdentity != null) {
          widget.store.setFaderDb(value);
        }
      });

  @override
  Widget build(BuildContext context) => _FocusedValue(
      focus: _focus,
      compact: widget.compact,
      alignment: widget.alignment,
      isCurrent: _current,
      allowNegativeInfinity: true);
}
