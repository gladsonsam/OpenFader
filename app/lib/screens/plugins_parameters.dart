import 'package:material_ui/material_ui.dart';

import '../core/plugin_rack.dart';
import '../core/plugin_store.dart';
import '../ui/console.dart';
import 'plugins_parts.dart';
import 'plugins_presets.dart';

/// Every parameter of one plugin. [place] names the channel it is on.
Future<void> showPluginParameters(
  BuildContext context,
  PluginStore store,
  PluginSlot slot,
  String place,
) => showConsoleDialog<void>(
  context,
  builder: (_) => PluginParameters(store: store, slot: slot, place: place),
);

class PluginParameters extends StatefulWidget {
  final PluginStore store;
  final PluginSlot slot;
  final String place;
  const PluginParameters({
    super.key,
    required this.store,
    required this.slot,
    required this.place,
  });

  @override
  State<PluginParameters> createState() => _PluginParametersState();
}

class _PluginParametersState extends State<PluginParameters> {
  late final PluginParams _params = widget.store.params(widget.slot.id);
  String _query = '';

  /// Fewer are found faster by looking.
  static const _searchFrom = 12;

  @override
  void initState() {
    super.initState();
    widget.store.watch(this);
    _params.refused.addListener(_showRefused);
  }

  @override
  void dispose() {
    widget.store.unwatch(this);
    _params.refused.removeListener(_showRefused);
    _params.dispose();
    super.dispose();
  }

  void _showRefused() {
    final message = _params.refused.value;
    if (message == null || !mounted) return;
    showConsoleFeedback(context, message, problem: true);
  }

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: Listenable.merge([widget.store, _params]),
    builder: (context, _) {
      // It goes with an undo, or when something else is loaded.
      final slot = widget.store.rack.slot(widget.slot.id);
      return PluginDialog(
        title: widget.slot.plugin.name,
        detail: '${widget.place}, ${widget.slot.plugin.detail}',
        actions: [PluginHistoryKeys(store: widget.store)],
        inserts: widget.store.inserts,
        child: slot == null
            ? const ConsoleStatus(
                label: 'This plugin is no longer in the chain',
                icon: Icons.extension_off_outlined,
                framed: false,
              )
            : Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  _head(context, slot),
                  const SizedBox(height: AppDesign.spaceSm),
                  Expanded(child: _body(slot)),
                ],
              ),
      );
    },
  );

  Widget _head(BuildContext context, PluginSlot slot) {
    final store = widget.store;
    final keys = Wrap(
      spacing: AppDesign.spaceSm,
      runSpacing: AppDesign.spaceXs,
      children: [
        ConsoleToggle(
          label: 'Use ${slot.plugin.name}',
          value: !slot.bypassed,
          onChanged: (on) =>
              changePlugins(context, () => store.setBypass(slot.id, !on)),
        ),
        ConsoleKey(
          label: 'Presets',
          onPressed: slot.missing
              ? null
              : () => showPluginPresets(context, store, slot),
          unavailableReason: 'This plugin is not installed.',
        ),
        if (slot.hasWindow && store.local)
          ConsoleKey(
            label: 'Window',
            icon: Icons.open_in_new,
            toggle: true,
            on: slot.windowOpen,
            onPressed: () => changePlugins(
              context,
              () => store.setWindow(slot.id, !slot.windowOpen),
            ),
          ),
      ],
    );
    if ((_params.list?.length ?? 0) <= _searchFrom) return keys;
    final search = PluginSearch(
      label: 'Search parameters',
      onChanged: (query) => setState(() => _query = query),
    );
    return LayoutBuilder(
      builder: (context, box) => box.maxWidth < AppDesign.narrowBreakpoint
          ? Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              spacing: AppDesign.spaceSm,
              children: [keys, search],
            )
          : Row(
              spacing: AppDesign.spaceMd,
              children: [
                keys,
                Expanded(child: search),
              ],
            ),
    );
  }

  Widget _body(PluginSlot slot) {
    if (slot.missing) {
      return const ConsoleStatus(
        label: 'Not installed',
        detail: 'Its settings are kept. It works again once it is installed.',
        icon: Icons.extension_off_outlined,
        framed: false,
      );
    }
    final list = _params.list;
    if (_params.error ?? (slot.loaded ? null : slot.error)
        case final String error) {
      return ConsoleStatus(
        label: 'No parameters to show',
        detail: error,
        icon: Icons.warning_amber_outlined,
        framed: false,
        action: ConsoleKey(
          label: 'Try again',
          onPressed: slot.loaded
              ? _params.retry
              : () =>
                    changePlugins(context, () => widget.store.restart(slot.id)),
        ),
      );
    }
    if (list == null || !slot.loaded) {
      return const ConsoleStatus(
        label: 'Loading parameters',
        icon: Icons.extension_outlined,
        loading: true,
        framed: false,
      );
    }
    final shown = [
      for (final param in list)
        if (_query.isEmpty ||
            '${param.group} ${param.name}'.toLowerCase().contains(_query))
          param,
    ];
    if (shown.isEmpty) {
      return ConsoleStatus(
        label: list.isEmpty
            ? 'This plugin has no parameters'
            : 'No parameter with this name',
        icon: Icons.tune_rounded,
        framed: false,
      );
    }
    return LayoutBuilder(
      builder: (context, box) {
        final lanes = box.maxWidth < AppDesign.narrowBreakpoint ? 1 : 2;
        final rows = _rows(shown, lanes);
        // Only the rows in sight are built; there can be hundreds.
        return ListView.builder(
          itemCount: rows.length,
          itemBuilder: (context, index) => switch (rows[index]) {
            (final String group, _) => Padding(
              padding: const EdgeInsets.only(
                top: AppDesign.spaceMd,
                bottom: AppDesign.spaceXs,
              ),
              child: Semantics(
                header: true,
                child: ConsoleText(
                  group,
                  weight: FontWeight.w600,
                  tone: ConsoleTextTone.muted,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                ),
              ),
            ),
            (_, final params) => Padding(
              padding: const EdgeInsets.only(bottom: AppDesign.spaceSm),
              child: Row(
                crossAxisAlignment: CrossAxisAlignment.start,
                spacing: AppDesign.spaceLg,
                children: [
                  for (var lane = 0; lane < lanes; lane++)
                    Expanded(
                      child: lane < params.length
                          ? _ParameterControl(
                              key: ValueKey(params[lane].id),
                              param: params[lane],
                              params: _params,
                            )
                          : const SizedBox.shrink(),
                    ),
                ],
              ),
            ),
          },
        );
      },
    );
  }

  /// Headings, and the parameters under them side by side.
  static List<(String?, List<PluginParam>)> _rows(
    List<PluginParam> params,
    int lanes,
  ) {
    final rows = <(String?, List<PluginParam>)>[];
    var group = '';
    for (final param in params) {
      final last = rows.lastOrNull;
      if (param.group != group) {
        group = param.group;
        if (group.isNotEmpty) rows.add((group, const []));
        rows.add((null, [param]));
      } else if (last == null || last.$2.length == lanes) {
        rows.add((null, [param]));
      } else {
        last.$2.add(param);
      }
    }
    return rows;
  }
}

class _ParameterControl extends StatelessWidget {
  final PluginParam param;
  final PluginParams params;
  const _ParameterControl({
    super.key,
    required this.param,
    required this.params,
  });

  @override
  Widget build(BuildContext context) => ListenableBuilder(
    listenable: Listenable.merge([param.value, param.text]),
    builder: (context, _) {
      final value = param.value.value;
      final text = param.text.value.isEmpty
          ? '${(value * 100).round()}%'
          : param.text.value;
      Widget row(Widget end) => ConstrainedBox(
        constraints: const BoxConstraints(minHeight: AppDesign.controlHeight),
        child: Row(
          spacing: AppDesign.spaceMd,
          children: [
            Expanded(
              child: ConsoleText(
                param.name,
                maxLines: 2,
                overflow: TextOverflow.ellipsis,
              ),
            ),
            end,
          ],
        ),
      );
      if (param.readOnly) {
        return MergeSemantics(
          child: Semantics(
            readOnly: true,
            child: row(
              Flexible(
                child: ConsoleText(
                  text,
                  tone: ConsoleTextTone.muted,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                ),
              ),
            ),
          ),
        );
      }
      if (param.isSwitch) {
        return row(
          ConsoleToggle(
            label: param.name,
            value: value >= .5,
            onChanged: (on) => params.move(param, on ? 1 : 0, done: true),
          ),
        );
      }
      return ConsoleSlider(
        label: param.name,
        text: text,
        value: value,
        min: 0,
        max: 1,
        resetValue: param.initial,
        onChanged: (value) => params.move(param, value, done: false),
        onChangeEnd: (value) => params.move(param, value, done: true),
      );
    },
  );
}
