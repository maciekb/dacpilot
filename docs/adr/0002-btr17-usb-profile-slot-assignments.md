# 0002 — Assign BTR17 USB profile slots per physical device

**Status:** accepted

A Headphone Profile is portable, but two BTR17 units can hold different curves in USER3. On first manual use, the user chooses a writable USER slot for the profile on that physical device. The desktop app, tray, shortcuts and automatic application share that assignment. Automatic application requires an existing assignment.

## Device and profile assignments

- If the BTR17 supplies no USB serial number, the user chooses the physical unit once per USB connection from locally named entries such as “Home BTR17” and “Office BTR17”. They can also add a unit or choose “Later”. A reconnect requires a fresh choice. Permission to write through a BLE companion remains a separate decision.
- Choosing “Later” keeps listening, manual preset selection and direct USER slot editing available. Automatic profile application waits. When the user returns to the device picker, the action names the unit and any profile that will be applied, for example “Use Home BTR17 and apply IE 600”.
- Each slot belongs to at most one profile on a given device. Transferring USER3 from one profile to another requires an explicit choice. The former profile stays in the local library and needs a new assignment before it can be applied to that device again.
- Each BTR17 has its own optional automatic USB profile. On upgrade, keep the local profiles. When the user first identifies a connected BTR17, offer the previous USB-wide choice and prompt for its slot before applying it. Accepting that suggestion configures the selected unit only. Each additional unit has its own setting and can use a different profile or leave automatic application off.
- A slot labelled “unassigned” can already hold a curve created in FiiO Control. The first application names the profile and slot and asks the user to replace the active curve. Later applications reuse that choice.
- Updating an existing profile under the same ID preserves its assignments. Deleting it removes all of its local slot assignments and clears any automatic selection of that profile. Its curves stay on the devices, including the curve currently playing.

## Applying a profile for listening

- Applying a profile selects its assigned slot and sets the curve for listening. Physical EQ OFF blocks application. A manual attempt tells the user to enable EQ and retry. An automatic attempt displays the reason it was skipped and expires there, even if the user later enables EQ.
- If the “next profile” shortcut reaches a profile without a slot, open the same slot picker as the manual Apply action. Keep the current profile and preset active until the user chooses a slot. Cancelling leaves the current listening settings in place.
- If USB disconnects while applying a curve, some settings may already have reached the device. Report the interruption, read the active curve on reconnect and let the user explicitly reapply the profile. Reconnecting alone must never replay the interrupted operation.
- If USB EQ was applied and the profile's gain or DAC filter was skipped, offer to apply just those missing settings when BLE becomes available. Obtain any required BLE consent and preserve the active USB curve, including later edits. Switching to another profile or slot dismisses this action.

## Saving a USER slot

- A user may edit and save a USER slot directly, even when it has no assigned profile. This leaves the local profile library and assignments untouched.
- Immediately before saving, read the active slot, preamp and bands from the device. If the read fails or the slot has changed, stop and retain the user's edits. If the slot still matches but its curve differs from the intended curve, withhold the save and offer to load the device curve or reapply the user's edits.
- Only an explicit **Save to DAC** sends the persistence command for the selected USER slot. Reading back the expected slot and curve confirms what is active for listening. If persistence has no independent confirmation, the app reports which slot it sent the save to and that persistence remains unconfirmed.
