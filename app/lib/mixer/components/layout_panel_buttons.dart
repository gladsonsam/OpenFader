part of 'layout_panel.dart';

/// The buttons someone added, by where they are. Each place ends with a tile
/// that adds one.
class _ButtonsTab extends StatelessWidget {
  final MixerController controller;
  final LayoutGestures gestures;
  const _ButtonsTab(this.controller, this.gestures);

  static const _least = AppDesign.touchTarget * 1.75;

  Widget _add(String label, ButtonPlace? place) => _Tile(
    label: label,
    height: _tallTile,
    onTap: () => controller.edit.point(place),
    child: const Icon(Icons.add),
  );

  /// Offers what can be changed about the button a hold asked for, once it is
  /// on screen.
  void _arrive(BuildContext anchor, ButtonPlace place, CustomButton button) {
    final edit = controller.edit;
    final spot = (channel: null, row: null, key: null, button: button.id);
    if (!edit.isAt(spot)) return;
    WidgetsBinding.instance.addPostFrameCallback((_) async {
      if (!anchor.mounted || !edit.arrive(spot)) return;
      await Scrollable.ensureVisible(anchor, alignment: .5);
      if (anchor.mounted) {
        await showButtonOptions(anchor, controller, place, button);
      }
    });
  }

  Widget _tile(ButtonPlace place, CustomButton button, {String? on}) => Builder(
    builder: (anchor) {
      _arrive(anchor, place, button);
      return _Tile(
      label: [
        if (button.many) button.title,
        for (final action in button.steps) buttonActionLabel(action),
        if (on != null) 'on $on',
        if (button.hold) 'while held',
      ].join(', '),
      caption: button.many
          ? button.title
          : button.action.kind != ButtonKind.muteGroup ||
                button.action.name.length > 2
          ? button.action.name
          : 'Group ${button.action.name}',
      height: _tallTile,
      onTap: () => showButtonOptions(anchor, controller, place, button),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        spacing: AppDesign.spaceXs,
        children: [
          if (button.many)
            Expanded(
              child: ButtonStepIcons(
                controller,
                button.steps,
                size: AppDesign.iconSize,
              ),
            )
          else
            Icon(
              buttonActionIcon(controller, button.action),
              size: AppDesign.iconSize,
            ),
          if (on != null)
            Flexible(
              child: ConsoleText(
                on,
                role: ConsoleTextRole.caption,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
              ),
            )
          else if (button.hold)
            const Icon(Icons.touch_app_outlined, size: AppDesign.iconSize),
        ],
      ),
    );
    },
  );

  Widget _place(String label, ButtonPlace place) {
    final edit = controller.edit;
    final buttons = edit.buttonsAt(place);
    return _SortTiles(
      gestures: gestures,
      least: _least,
      height: _tallTile,
      keys: [for (final button in buttons) button.id],
      tile: (id) => _tile(
        place,
        buttons.firstWhere(
          (button) => button.id == id,
          orElse: () => buttons.first,
        ),
      ),
      place: (id, to) => edit.sortButton(place, id, to),
      last: _add(label, place),
    );
  }

  @override
  Widget build(BuildContext context) {
    final names = {
      for (final channel in controller.pageOptions) channel.key: channel.name,
    };
    return _Groups([
      _Group('On this page', children: [_place('Add to this page', pagePlace)]),
      _Group(
        'In the sidebar',
        children: [_place('Add to the sidebar', sidebarPlace)],
      ),
      if (controller.pageLayout?.tiles.any(
            (tile) => tile.control == PieceKind.strip,
          ) !=
          false)
        _Group(
          'On a strip',
          children: [
            _Tiles(
              least: _least,
              children: [
                for (final MapEntry(key: strip, value: buttons)
                    in controller.activeLayer.buttons.entries)
                  if (strip != pageButtons)
                    for (final button in buttons)
                      _tile(
                        (sidebar: false, strip: strip),
                        button,
                        on: names[strip] ?? controller.store.engine.placeOfKey(strip),
                      ),
                _add('Add to a strip', null),
              ],
            ),
          ],
        ),
    ]);
  }
}
