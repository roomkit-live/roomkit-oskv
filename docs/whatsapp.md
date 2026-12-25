# Control the computer from WhatsApp

Call OSKV with video from your phone. Your voice replaces the microphone and the call shows the screen of the computer. OSKV takes the same requests as at the desk and shows its replies in the picture. It does not speak.

## What you need

- A second WhatsApp account for OSKV. An account cannot call itself, so OSKV is linked to one and you call it from another.
- [Voice input](models.md), a provider and the desktop permissions, ready on the computer.
- A computer that is awake, unlocked and online. OSKV cannot wake it or unlock it.

This feature is experimental and off by default. OSKV connects through [RoomKit Providers](https://github.com/roomkit-live/roomkit-providers) as an unofficial linked device. Meta does not support it and can ban an account that uses one. Do not link an account that you cannot afford to lose.

## Set it up

1. Open **Settings → Experimental** and turn on **Control from WhatsApp**. A **WhatsApp** page appears in Settings.
2. Open that page and choose **Show the code**.
3. On the phone of the second account, open WhatsApp, then **Linked devices** and **Link a device**. Scan the code.
4. Under **Phones that can call**, add the number of your usual phone with its country code.
5. From that phone, start a video call to the second account. OSKV answers by itself.

If OSKV does not answer your first call, look at the **WhatsApp** page. WhatsApp can hide a number behind an identifier. The page then shows the unanswered call with its time, and **Allow** adds that identifier. Compare the time with the call log of your phone, and allow only your own call. A call stays on the page for five minutes, and the page shows three callers at most. Call again if yours is gone.

**Call** rings a phone from the computer, for example before you leave your desk. It needs the number and not the identifier. OSKV hangs up after a minute without an answer.

## If the connection stops

OSKV connects again by itself after a network problem. It stops when WhatsApp refuses the connection, locks the account or gives the link to another program, because repeated attempts could get the account banned. The page then says what to do and shows **Try again**. Nobody can call OSKV until you press it or restart OSKV.

## During a call

- The picture is the screen that OSKV controls, about ten times per second. Hold the phone sideways to read it. Black bars then keep the sides of the screen visible, because WhatsApp fills the display of the phone and cuts what goes past it.
- Leave your camera on. OSKV reads the shape of its picture to know how you hold the phone, and never decodes or keeps the picture. With the camera off, OSKV keeps the last position that it knew.
- Only the phone is heard. If OSKV was listening at the computer, that microphone closes when the call starts and stays closed after it. A call does not interrupt a sentence or a spoken task: OSKV does not answer it.
- The bar of OSKV shows **Controlled by** and the WhatsApp logo until the call ends.
- The text over the picture is the state, the reply or the gesture under review. A ring marks the target of that gesture.
- Say “stop” to interrupt a task or “hang up” to end the call. Hanging up on either side stops the spoken task. A task that was typed on the computer continues.
- Mute the microphone in WhatsApp to be ignored. A mute on the bar of OSKV can only be lifted on the computer.

## Approve a gesture

The approval rules do not change. When a gesture needs one, OSKV sends its text to the caller's WhatsApp chat with **Approve** and **Cancel**. Open the chat, read the text and press a button within 30 seconds. The prompt on the computer stays available. The first answer counts.

Each message answers one gesture and works once. Spoken words never approve anything. A text above 900 characters does not fit in a message, so it can only be approved on the computer.

## Who can control the computer

Whoever holds an allowed phone sees the screen and controls the computer. Lock that phone, remove one that you no longer use and turn off **Answer video calls** when you do not need them. Turning off **Control from WhatsApp** also ends the call and disconnects OSKV, but the account stays linked. OSKV does not answer unknown callers, voice calls or groups. It drops every message that is not one of its buttons, without keeping it.

The keys of the linked device are in the `whatsapp` directory under OSKV's configuration directory. Anyone who copies them can use the account. **Unlink** removes the device from the account and resets those keys. You can also remove OSKV under **Linked devices** on the phone.

**Unlink** needs WhatsApp to confirm. Without a connection, or if the phone removed OSKV first, the account stays on the page. Check **Linked devices** on the phone, then choose **Forget** to delete the keys of this computer only. A device that is still in that list stays linked for WhatsApp.

Audio and video go through WhatsApp with its call encryption. Speech is still transcribed on the computer. Screen images and text go to the selected provider as usual.
