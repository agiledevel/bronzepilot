// Command statusprobehelper is a synthetic, bounded stdio peer for service tests.
// Probe configuration selects a scenario; it never contains real credentials.
package main

import (
	"bufio"
	"encoding/binary"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"time"

	"github.com/agiledevel/bronzepilot/helper/internal/protocol"
	pb "github.com/agiledevel/bronzepilot/helper/internal/protocol/helper/v1"
	"google.golang.org/protobuf/proto"
)

var buildIdentity = "development"

func main() {
	time.AfterFunc(20*time.Second, func() { os.Exit(3) })
	exe, err := os.Executable()
	if err != nil {
		os.Exit(2)
	}
	dir := filepath.Dir(exe)
	if len(os.Args) == 2 && os.Args[1] == "watch-stderr" {
		child := exec.Command(filepath.Join(dir, "peer"+filepath.Ext(exe)), "hold-stderr")
		child.Stderr = os.Stderr
		if child.Start() != nil {
			os.Exit(2)
		}
		_ = os.Stderr.Close()
		if child.Wait() != nil {
			os.Exit(2)
		}
		if mark(dir, "descendant-exit") != nil {
			os.Exit(2)
		}
		return
	}
	if len(os.Args) == 2 && os.Args[1] == "hold-stderr" {
		if os.WriteFile(filepath.Join(dir, "descendant-ready"), []byte(fmt.Sprint(os.Getpid())), 0600) != nil {
			os.Exit(2)
		}
		wait(dir, "descendant-release")
		return
	}
	marker, err := os.OpenFile(filepath.Join(dir, fmt.Sprintf("launch-%d", os.Getpid())), os.O_CREATE|os.O_EXCL|os.O_WRONLY, 0600)
	if err != nil {
		os.Exit(2)
	}
	_ = marker.Close()
	if serve(bufio.NewReader(os.Stdin), os.Stdout, dir) != nil {
		os.Exit(2)
	}
}

func send(w io.Writer, e *pb.Envelope) error {
	b, err := proto.Marshal(e)
	if err != nil {
		return err
	}
	return protocol.WriteFrame(w, b)
}
func envelope(kind pb.MessageKind, id string) *pb.Envelope {
	return &pb.Envelope{ProtocolMajor: 1, Kind: kind, RequestId: id}
}
func mark(dir, name string) error {
	f, err := os.OpenFile(filepath.Join(dir, name), os.O_CREATE|os.O_EXCL|os.O_WRONLY, 0600)
	if err != nil {
		return err
	}
	return f.Close()
}
func wait(dir, name string) {
	for {
		if _, err := os.Stat(filepath.Join(dir, name)); err == nil {
			return
		}
		runtime.Gosched()
	}
}
func initial(w io.Writer, id string) error {
	e := envelope(pb.MessageKind_MESSAGE_KIND_TALOS_PROBE_RESPONSE, id)
	e.Payload = &pb.Envelope_TalosProbeResponse{TalosProbeResponse: &pb.TalosProbeResponse{Version: "v1.14.2", Stage: "running", Ready: true, Generation: 1}}
	return send(w, e)
}
func event(id string, seq, gen uint64, snapshot bool) *pb.Envelope {
	e := envelope(pb.MessageKind_MESSAGE_KIND_TALOS_STATUS_EVENT, id)
	e.Sequence = seq
	e.Payload = &pb.Envelope_TalosStatusEvent{TalosStatusEvent: &pb.TalosStatusEvent{Stage: "running", Ready: true, Generation: gen, Snapshot: snapshot}}
	return e
}
func ended(w io.Writer, id string, seq uint64, code string) error {
	e := envelope(pb.MessageKind_MESSAGE_KIND_TALOS_STREAM_ENDED, id)
	e.Sequence = seq
	e.Payload = &pb.Envelope_TalosStreamEnded{TalosStreamEnded: &pb.TalosStreamEnded{Code: code}}
	return send(w, e)
}
func status(w io.Writer, id, identity string) error {
	e := envelope(pb.MessageKind_MESSAGE_KIND_STATUS_RESPONSE, id)
	e.Payload = &pb.Envelope_StatusResponse{StatusResponse: &pb.StatusResponse{BuildIdentity: identity, Capabilities: []string{"status", "talos_probe"}}}
	return send(w, e)
}
func startPartial(w io.Writer, e *pb.Envelope, body bool) ([]byte, error) {
	b, err := proto.Marshal(e)
	if err != nil {
		return nil, err
	}
	var h [4]byte
	binary.BigEndian.PutUint32(h[:], uint32(len(b)))
	frame := append(h[:], b...)
	cut := 2
	if body {
		cut = 4 + len(b)/2
	}
	if _, err = w.Write(frame[:cut]); err != nil {
		return nil, err
	}
	return frame[cut:], nil
}

func serve(r *bufio.Reader, w io.Writer, dir string) error {
	var scenario, probeID, pending string
	var partial []byte
	var descendant *exec.Cmd
	defer func() {
		if descendant != nil {
			_ = os.WriteFile(filepath.Join(dir, "descendant-release"), nil, 0600)
			_ = descendant.Wait()
		}
	}()
	count, statuses := 0, 0
	seen := map[string]bool{}
	for count < 32 {
		raw, err := protocol.ReadFrame(r)
		if errors.Is(err, protocol.ErrCleanEOF) {
			return nil
		}
		if err != nil {
			return err
		}
		count++
		q := new(pb.Envelope)
		if err = proto.Unmarshal(raw, q); err != nil {
			return err
		}
		if q.RequestId == "" || seen[q.RequestId] {
			return errors.New("duplicate request ID")
		}
		seen[q.RequestId] = true
		switch q.Kind {
		case pb.MessageKind_MESSAGE_KIND_HANDSHAKE_REQUEST:
			e := envelope(pb.MessageKind_MESSAGE_KIND_HANDSHAKE_RESPONSE, q.RequestId)
			e.Payload = &pb.Envelope_HandshakeResponse{HandshakeResponse: &pb.HandshakeResponse{ProtocolMajor: 1, BuildIdentity: buildIdentity, Capabilities: []string{"status", "talos_probe"}}}
			if err = send(w, e); err != nil {
				return err
			}
		case pb.MessageKind_MESSAGE_KIND_TALOS_PROBE_REQUEST:
			if probeID != "" {
				return errors.New("overlapping probe")
			}
			probeID = q.RequestId
			scenario = string(q.GetTalosProbeRequest().TalosConfig)
			if strings.HasPrefix(scenario, "desc-") {
				exe, err := os.Executable()
				if err != nil {
					return err
				}
				descendant = exec.Command(filepath.Join(dir, "watcher"+filepath.Ext(exe)), "watch-stderr")
				descendant.Stderr = os.Stderr
				if err = mark(dir, "watcher-started"); err != nil {
					return err
				}
				if err = descendant.Start(); err != nil {
					return err
				}
				wait(dir, "descendant-ready")
			}
			if err = mark(dir, "probe"); err != nil {
				return err
			}
			if scenario == "startup" {
				continue
			}
			if err = initial(w, probeID); err != nil {
				return err
			}
			if strings.HasPrefix(scenario, "partial") {
				partial, err = startPartial(w, event(probeID, 1, 1, false), scenario == "partial-body")
				if err != nil {
					return err
				}
			}
			if scenario == "normal" {
				if err = send(w, event(probeID, 1, 1, false)); err != nil {
					return err
				}
				if err = send(w, event(probeID, 2, 1, false)); err != nil {
					return err
				}
			}
		case pb.MessageKind_MESSAGE_KIND_STATUS_REQUEST:
			if probeID == "" {
				if _, err := os.Stat(filepath.Join(dir, "hold-idle-status")); err == nil {
					if err = mark(dir, "idle-status-received"); err != nil {
						return err
					}
					wait(dir, "release-idle-status")
				}
				if err = status(w, q.RequestId, buildIdentity); err != nil {
					return err
				}
				continue
			}
			statuses++
			if err = mark(dir, fmt.Sprintf("status-%d", statuses)); err != nil {
				return err
			}
			switch {
			case scenario == "startup":
				if err = status(w, q.RequestId, buildIdentity); err != nil {
					return err
				}
				if err = initial(w, probeID); err != nil {
					return err
				}
				if err = ended(w, probeID, 1, "stream_complete"); err != nil {
					return err
				}
				probeID = ""
			case scenario == "normal":
				if err = status(w, q.RequestId, buildIdentity); err != nil {
					return err
				}
				if statuses == 2 {
					if err = send(w, event(probeID, 3, 1, false)); err != nil {
						return err
					}
					if err = ended(w, probeID, 4, "stream_complete"); err != nil {
						return err
					}
					probeID = ""
				}
			case strings.HasPrefix(scenario, "partial"):
				if _, err = w.Write(partial); err != nil {
					return err
				}
				if err = status(w, q.RequestId, buildIdentity); err != nil {
					return err
				}
				e := envelope(pb.MessageKind_MESSAGE_KIND_TALOS_STREAM_STALE, probeID)
				e.Sequence = 1
				e.Payload = &pb.Envelope_TalosStreamStale{TalosStreamStale: &pb.TalosStreamStale{}}
				if err = send(w, e); err != nil {
					return err
				}
				if err = send(w, event(probeID, 2, 2, true)); err != nil {
					return err
				}
				if err = ended(w, probeID, 3, "stream_complete"); err != nil {
					return err
				}
				probeID = ""
			case scenario == "drop":
				if statuses == 1 {
					wait(dir, "release")
					if err = status(w, q.RequestId, buildIdentity); err != nil {
						return err
					}
				} else {
					if err = status(w, q.RequestId, buildIdentity); err != nil {
						return err
					}
					if err = ended(w, probeID, 1, "stream_complete"); err != nil {
						return err
					}
					probeID = ""
				}
			case scenario == "closed":
				if err = send(w, event(probeID, 1, 1, false)); err != nil {
					return err
				}
				if err = status(w, q.RequestId, buildIdentity); err != nil {
					return err
				}
			case scenario == "unauthorized-pending":
				e := envelope(pb.MessageKind_MESSAGE_KIND_ERROR, probeID)
				e.Payload = &pb.Envelope_Error{Error: &pb.ProtocolError{Code: "talos_unauthorized", SafeMessage: "denied"}}
				if err = send(w, e); err != nil {
					return err
				}
				if err = mark(dir, "unauthorized-sent"); err != nil {
					return err
				}
			case strings.HasPrefix(scenario, "desc-") || strings.HasPrefix(scenario, "cancel-hold-"):
				pending = q.RequestId
			case strings.HasPrefix(scenario, "cancel") || scenario == "shutdown":
				pending = q.RequestId
			case scenario == "wrong-id":
				if err = status(w, "foreign-id", buildIdentity); err != nil {
					return err
				}
			case scenario == "wrong-kind":
				e := envelope(pb.MessageKind_MESSAGE_KIND_SHUTDOWN_RESPONSE, q.RequestId)
				e.Payload = &pb.Envelope_ShutdownResponse{ShutdownResponse: &pb.ShutdownResponse{}}
				if err = send(w, e); err != nil {
					return err
				}
			case scenario == "wrong-build":
				if err = status(w, q.RequestId, "synthetic-secret-marker"); err != nil {
					return err
				}
			case scenario == "exit":
				return nil
			case scenario == "withhold":
				// Timed traffic spans the status deadline so resetting that deadline
				// on each unrelated event is observable.
				ticker := time.NewTicker(250 * time.Millisecond)
				for i := uint64(1); i <= 24; i++ {
					<-ticker.C
					if err = send(w, event(probeID, i, 1, false)); err != nil {
						ticker.Stop()
						return err
					}
				}
				ticker.Stop()
			default:
				return errors.New("unknown scenario")
			}
		case pb.MessageKind_MESSAGE_KIND_TALOS_CANCEL_REQUEST:
			if q.GetTalosCancelRequest().SubscriptionRequestId != probeID {
				return errors.New("wrong cancellation owner")
			}
			if scenario == "desc-cancel-only" {
				if pending == "" {
					return errors.New("status request missing")
				}
				if err = status(w, pending, buildIdentity); err != nil {
					return err
				}
				if err = mark(dir, "cancel-received"); err != nil {
					return err
				}
				continue
			}
			if scenario == "desc-cancel" {
				if err = mark(dir, "cancel-received"); err != nil {
					return err
				}
				continue
			}
			if scenario == "cancel-missing" {
				ticker := time.NewTicker(200 * time.Millisecond)
				for i := uint64(1); i <= 12; i++ {
					<-ticker.C
					if err = send(w, event(probeID, i, 1, false)); err != nil {
						ticker.Stop()
						return err
					}
				}
				ticker.Stop()
				continue
			}
			if scenario == "shutdown" {
				if err = mark(dir, "cancel-received"); err != nil {
					return err
				}
				continue
			}
			reply := envelope(pb.MessageKind_MESSAGE_KIND_TALOS_CANCEL_RESPONSE, q.RequestId)
			reply.Payload = &pb.Envelope_TalosCancelResponse{TalosCancelResponse: &pb.TalosCancelResponse{}}
			if scenario == "cancel-natural" {
				reply = envelope(pb.MessageKind_MESSAGE_KIND_ERROR, q.RequestId)
				reply.Payload = &pb.Envelope_Error{Error: &pb.ProtocolError{Code: "unknown_subscription", SafeMessage: "subscription ended"}}
			}
			if scenario == "cancel-terminal-first" || scenario == "cancel-natural" || scenario == "cancel-hold-terminal" {
				code := "cancelled"
				if scenario == "cancel-natural" {
					code = "stream_complete"
				}
				if err = ended(w, probeID, 1, code); err != nil {
					return err
				}
			}
			if pending != "" && !strings.HasPrefix(scenario, "cancel-hold-") {
				if err = status(w, pending, buildIdentity); err != nil {
					return err
				}
				pending = ""
			}
			if err = send(w, reply); err != nil {
				return err
			}
			if scenario != "cancel-terminal-first" && scenario != "cancel-natural" && scenario != "cancel-hold-terminal" {
				sequence := uint64(1)
				if scenario == "closed" {
					sequence = 2
				}
				if err = ended(w, probeID, sequence, "cancelled"); err != nil {
					return err
				}
			}
			if strings.HasPrefix(scenario, "cancel-hold-") {
				if err = mark(dir, "cancel-outcomes-sent"); err != nil {
					return err
				}
			}
			probeID = ""
		case pb.MessageKind_MESSAGE_KIND_SHUTDOWN_REQUEST:
			e := envelope(pb.MessageKind_MESSAGE_KIND_SHUTDOWN_RESPONSE, q.RequestId)
			e.Payload = &pb.Envelope_ShutdownResponse{ShutdownResponse: &pb.ShutdownResponse{}}
			return send(w, e)
		default:
			return errors.New("unexpected request")
		}
	}
	return errors.New("frame budget exceeded")
}
